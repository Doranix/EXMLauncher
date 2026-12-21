//! Багатопотоковий асинхронний завантажувач (`NetJob`):
//! - обмеження паралельності через `Semaphore` (16–32 потоки);
//! - таймаут 15 с на запит, експоненційні ретраї (без ретраїв на HTTP 404);
//! - потокова перевірка SHA-1 на льоту та атомарний запис через тимчасовий файл;
//! - тротлінг подій прогресу `CoreEvent::TaskProgress`;
//! - коректне скасування через `CancellationToken`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::StreamExt;
use sha1::{Digest, Sha1};
use sha2::Sha256;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use exm_core::contract::CoreEvent;
use exm_core::error::{CoreError, CoreResult};
use exm_core::fs::atomic::AtomicFileWriter;
use exm_core::model::{TaskId, TaskStage};
use exm_core::task::EventSink;
use exm_core::store;

/// Конфігурація `NetJob`.
#[derive(Debug, Clone)]
pub struct NetJobConfig {
    /// Максимум одночасних завантажень (рекомендовано 16–32).
    pub max_concurrency: usize,
    /// Кількість повторних спроб при мережевих помилках (крім HTTP 404).
    pub max_retries: usize,
    /// Таймаут HTTP-запиту.
    pub timeout: Duration,
    /// Мінімальний інтервал між подіями `TaskProgress`.
    pub progress_throttle: Duration,
}

impl Default for NetJobConfig {
    fn default() -> Self {
        Self {
            max_concurrency: 24,
            max_retries: 3,
            timeout: Duration::from_secs(15),
            progress_throttle: Duration::from_millis(100),
        }
    }
}

/// Опис одного файлу для завантаження.
#[derive(Debug, Clone)]
pub struct DownloadItem {
    pub url: String,
    pub dest: PathBuf,
    pub sha1: Option<String>,
    pub sha256: Option<String>,
    pub size: Option<u64>,
}

/// Черга паралельного завантаження файлів.
#[derive(Debug, Clone)]
pub struct NetJob {
    pub items: Vec<DownloadItem>,
    pub config: NetJobConfig,
}

impl NetJob {
    pub fn new(items: Vec<DownloadItem>) -> Self {
        Self {
            items,
            config: NetJobConfig::default(),
        }
    }

    pub fn with_config(items: Vec<DownloadItem>, config: NetJobConfig) -> Self {
        Self { items, config }
    }

    /// Виконує завантаження без прогрес-подій (зручно для тестів та внутрішніх викликів).
    pub async fn execute(&self) -> CoreResult<()> {
        let client = build_http_client(self.config.timeout)?;
        self.execute_with_progress(
            &client,
            TaskId::new(),
            TaskStage::Downloading,
            None,
            CancellationToken::new(),
        )
        .await
    }

    /// Запускає паралельне завантаження з тротлінгом `CoreEvent::TaskProgress` і скасуванням.
    pub async fn execute_with_progress(
        &self,
        client: &reqwest::Client,
        task_id: TaskId,
        stage: TaskStage,
        sink: Option<&EventSink>,
        cancel: CancellationToken,
    ) -> CoreResult<()> {
        if self.items.is_empty() {
            return Ok(());
        }

        let total_known = self.items.iter().all(|i| i.size.is_some());
        let bytes_total = if total_known {
            Some(self.items.iter().filter_map(|i| i.size).sum::<u64>())
        } else {
            None
        };

        let progress = Arc::new(ProgressTracker::new(
            task_id,
            stage,
            bytes_total,
            sink.cloned(),
            self.config.progress_throttle,
        ));
        progress.emit_force();

        let concurrency = self.config.max_concurrency.clamp(1, 32);
        let semaphore = Arc::new(Semaphore::new(concurrency));
        let mut join_set = JoinSet::new();

        for item in self.items.clone() {
            let sem = Arc::clone(&semaphore);
            let client = client.clone();
            let cancel = cancel.clone();
            let progress = Arc::clone(&progress);
            let cfg = self.config.clone();

            join_set.spawn(async move {
                let _permit = tokio::select! {
                    _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                    permit = sem.acquire_owned() => {
                        permit.map_err(|_| CoreError::Cancelled)?
                    }
                };

                download_item_with_retries(&client, &item, &cfg, &cancel, &progress).await
            });
        }

        let mut first_err: Option<CoreError> = None;
        while let Some(res) = join_set.join_next().await {
            match res {
                Ok(Ok(())) => {}
                Ok(Err(err)) => {
                    if first_err.is_none() {
                        first_err = Some(err);
                        // При першій критичній помилці зупиняємо решту задач.
                        cancel.cancel();
                    }
                }
                Err(join_err) => {
                    if first_err.is_none() {
                        first_err = Some(CoreError::Internal(format!(
                            "збій задачі завантаження: {join_err}"
                        )));
                        cancel.cancel();
                    }
                }
            }
        }

        progress.emit_force();

        if let Some(err) = first_err {
            return Err(err);
        }
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        Ok(())
    }
}

/// Створює стандартний HTTP-клієнт ядра з User-Agent та таймаутом підключення.
pub fn build_http_client(timeout: Duration) -> CoreResult<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(format!("EXMLauncher/{}", exm_core::CORE_VERSION))
        .connect_timeout(timeout)
        // Таймаут простою читання, а не всього запиту: великі JAR не обриваються на повільних каналах.
        .read_timeout(timeout)
        .build()
        .map_err(CoreError::Network)
}

struct ProgressTracker {
    task_id: TaskId,
    stage: TaskStage,
    bytes_done: AtomicU64,
    bytes_total: Option<u64>,
    sink: Option<EventSink>,
    throttle: Duration,
    last_emit: Mutex<Instant>,
}

impl ProgressTracker {
    fn new(
        task_id: TaskId,
        stage: TaskStage,
        bytes_total: Option<u64>,
        sink: Option<EventSink>,
        throttle: Duration,
    ) -> Self {
        Self {
            task_id,
            stage,
            bytes_done: AtomicU64::new(0),
            bytes_total,
            sink,
            throttle,
            last_emit: Mutex::new(Instant::now() - throttle),
        }
    }

    fn add_bytes(&self, delta: u64) {
        if delta == 0 {
            return;
        }
        let done = self.bytes_done.fetch_add(delta, Ordering::Relaxed) + delta;
        self.maybe_emit(done, false);
    }

    fn rollback_bytes(&self, delta: u64) {
        if delta == 0 {
            return;
        }
        let _ = self
            .bytes_done
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                Some(cur.saturating_sub(delta))
            });
    }

    fn emit_force(&self) {
        let done = self.bytes_done.load(Ordering::Relaxed);
        self.maybe_emit(done, true);
    }

    fn maybe_emit(&self, done: u64, force: bool) {
        let Some(sink) = &self.sink else {
            return;
        };
        let should_emit = if force {
            if let Ok(mut last) = self.last_emit.lock() {
                *last = Instant::now();
            }
            true
        } else if let Ok(mut last) = self.last_emit.lock() {
            if last.elapsed() >= self.throttle {
                *last = Instant::now();
                true
            } else {
                false
            }
        } else {
            false
        };

        if should_emit {
            sink.try_emit(CoreEvent::TaskProgress {
                task_id: self.task_id,
                stage: self.stage,
                bytes_done: done,
                bytes_total: self.bytes_total,
            });
        }
    }
}

async fn download_item_with_retries(
    client: &reqwest::Client,
    item: &DownloadItem,
    cfg: &NetJobConfig,
    cancel: &CancellationToken,
    progress: &ProgressTracker,
) -> CoreResult<()> {
    if cancel.is_cancelled() {
        return Err(CoreError::Cancelled);
    }

    // Повторна перевірка кешу перед завантаженням (запобігає зайвому трафіку).
    if store::is_cached_file_valid_hashes(
        &item.dest,
        item.sha1.as_deref(),
        item.sha256.as_deref(),
        item.size,
    )
    .await?
    {
        if let Some(sz) = item.size {
            progress.add_bytes(sz);
        }
        return Ok(());
    }

    let attempts = cfg.max_retries.saturating_add(1);
    let mut last_err: Option<CoreError> = None;

    for attempt in 0..attempts {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        match download_once(client, item, cfg.timeout, cancel, progress).await {
            Ok(()) => return Ok(()),
            // HTTP 404 і скасування ніколи не ретраїмо (інваріант Фази 1).
            Err(err @ CoreError::NotFound(_)) => return Err(err),
            Err(CoreError::Cancelled) => return Err(CoreError::Cancelled),
            Err(err) => {
                last_err = Some(err);
                if attempt + 1 < attempts {
                    let backoff = Duration::from_millis(300 * (1u64 << attempt.min(5)));
                    tokio::select! {
                        _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                        _ = tokio::time::sleep(backoff) => {}
                    }
                }
            }
        }
    }

    Err(last_err.unwrap_or_else(|| CoreError::Internal("помилка завантаження".into())))
}

async fn download_once(
    client: &reqwest::Client,
    item: &DownloadItem,
    _timeout: Duration,
    cancel: &CancellationToken,
    progress: &ProgressTracker,
) -> CoreResult<()> {
    let resp = tokio::select! {
        _ = cancel.cancelled() => return Err(CoreError::Cancelled),
        res = client.get(&item.url).send() => res?,
    };

    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(CoreError::NotFound(item.url.clone()));
    }
    let resp = resp.error_for_status()?;

    let mut writer = AtomicFileWriter::create(&item.dest).await?;
    let mut written_this_attempt = 0u64;
    let check_sha1 = item.sha1.as_deref().is_some_and(|s| !s.trim().is_empty());
    let check_sha256 = item.sha256.as_deref().is_some_and(|s| !s.trim().is_empty());
    let mut sha1_hasher = check_sha1.then(Sha1::new);
    let mut sha256_hasher = check_sha256.then(Sha256::new);
    let mut stream = resp.bytes_stream();

    let stream_res = async {
        while let Some(chunk_res) = tokio::select! {
            _ = cancel.cancelled() => return Err(CoreError::Cancelled),
            next = stream.next() => next,
        } {
            let chunk = chunk_res?;
            if let Some(h) = &mut sha1_hasher {
                h.update(&chunk);
            }
            if let Some(h) = &mut sha256_hasher {
                h.update(&chunk);
            }
            writer.write_all(&chunk).await?;
            let len = chunk.len() as u64;
            written_this_attempt += len;
            progress.add_bytes(len);
        }

        if let (Some(expected), Some(h)) = (&item.sha1, sha1_hasher) {
            let actual = hex::encode(h.finalize());
            if !actual.eq_ignore_ascii_case(expected.trim()) {
                return Err(CoreError::HashMismatch {
                    path: item.dest.clone(),
                    expected: expected.clone(),
                    actual,
                });
            }
        }

        if let (Some(expected), Some(h)) = (&item.sha256, sha256_hasher) {
            let actual = hex::encode(h.finalize());
            if !actual.eq_ignore_ascii_case(expected.trim()) {
                return Err(CoreError::HashMismatch {
                    path: item.dest.clone(),
                    expected: expected.clone(),
                    actual,
                });
            }
        }

        Ok::<(), CoreError>(())
    }
    .await;

    match stream_res {
        Ok(()) => writer.commit().await,
        Err(err) => {
            writer.abort().await;
            progress.rollback_bytes(written_this_attempt);
            Err(err)
        }
    }
}
