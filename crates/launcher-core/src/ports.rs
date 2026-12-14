//! Трейти-порти для інверсії залежностей між `launcher-core`,
//! `launcher-modplatform` та `launcher-net`.

use std::path::PathBuf;

use async_trait::async_trait;

use crate::error::CoreResult;
use crate::model::{
    AccessMode, ArtifactDestination, ArtifactId, ContentPlatform, ContentQuery, ContentSearchHit,
    FriendCode, InstanceId, InstanceSuggestion, InterceptedArtifact, ModUpdateInfo, NodeId,
    OpenWorld, ServerConfig, ServerId, StoredMod, SyncManifest, SyncPlan, SyncPlanId,
    WorldSessionId,
};

/// Порт каталогів модів, локальної мод-бази, модпаків та download-interceptor (Фаза 2).
#[async_trait]
pub trait ModPlatformPort: Send + Sync {
    async fn search_content(&self, query: ContentQuery) -> CoreResult<(Vec<ContentSearchHit>, u32)>;

    async fn install_content(
        &self,
        instance_id: InstanceId,
        platform: ContentPlatform,
        project_id: String,
        version_id: Option<String>,
    ) -> CoreResult<()>;

    async fn toggle_instance_mod(
        &self,
        instance_id: InstanceId,
        file_name: String,
        enabled: bool,
    ) -> CoreResult<()>;

    async fn refresh_mod_library(&self) -> CoreResult<Vec<StoredMod>>;

    async fn import_modpack(&self, path: PathBuf) -> CoreResult<InstanceId>;

    async fn export_modpack(
        &self,
        instance_id: InstanceId,
        dest: PathBuf,
        platform: ContentPlatform,
    ) -> CoreResult<()>;

    async fn resolve_download_artifact(
        &self,
        path: PathBuf,
    ) -> CoreResult<(InterceptedArtifact, Vec<InstanceSuggestion>)>;

    async fn apply_intercepted_artifact(
        &self,
        artifact_id: ArtifactId,
        destination: ArtifactDestination,
        delete_source: bool,
    ) -> CoreResult<()>;

    async fn dismiss_intercepted_artifact(
        &self,
        artifact_id: ArtifactId,
        remember: bool,
    ) -> CoreResult<()>;

    async fn set_interceptor_enabled(&self, enabled: bool) -> CoreResult<()>;

    /// Видалити мод з інстансу (та його packwiz-індекс).
    async fn remove_instance_mod(&self, _instance_id: InstanceId, _file_name: String) -> CoreResult<()> {
        Ok(())
    }

    /// Встановити мод із локальної мод-бази `store/mods/<sha256>.jar` в інстанс.
    async fn install_stored_mod(&self, _sha256: String, _instance_id: InstanceId) -> CoreResult<()> {
        Ok(())
    }

    /// Оновити конфігурацію платформи (API-ключ CurseForge, спостережувані папки, стан watcher).
    async fn configure(
        &self,
        _curseforge_api_key: Option<String>,
        _watched_dirs: Vec<PathBuf>,
        _interceptor_enabled: bool,
    ) -> CoreResult<()> {
        Ok(())
    }

    /// Підключити `EventSink` для фонової емісії `ArtifactIntercepted` та `TaskProgress`.
    async fn attach_sink(&self, _sink: crate::runtime::EventSink) -> CoreResult<()> {
        Ok(())
    }

    /// Перевірити доступні оновлення модів інстансу через Modrinth bulk API.
    async fn check_mod_updates(
        &self,
        _instance_id: InstanceId,
    ) -> CoreResult<(Vec<ModUpdateInfo>, bool)> {
        Ok((Vec::new(), false))
    }

    /// Оновити обрані моди інстансу зі збереженням snapshot для відкоту.
    async fn update_instance_mods(
        &self,
        _instance_id: InstanceId,
        _updates: Vec<ModUpdateInfo>,
    ) -> CoreResult<usize> {
        Ok(0)
    }

    /// Відкотити моди інстансу до попереднього snapshot.
    async fn rollback_mods_snapshot(&self, _instance_id: InstanceId) -> CoreResult<usize> {
        Ok(0)
    }

    /// Імпортувати модпак за URL на Packwiz `pack.toml`.
    async fn import_packwiz_url(
        &self,
        _url: String,
        _name: Option<String>,
    ) -> CoreResult<InstanceId> {
        Err(crate::error::CoreError::NotImplemented("import_packwiz_url"))
    }

    /// Встановити рекомендований пакет оптимізації FPS (Sodium/Embeddium, Lithium, FerriteCore, ImmediatelyFast).
    /// Повертає `(назви_встановлених, вже_були_встановлені, недоступні_для_версії)`.
    async fn install_optimization_pack(
        &self,
        _instance_id: InstanceId,
    ) -> CoreResult<(Vec<String>, usize, usize)> {
        Err(crate::error::CoreError::NotImplemented(
            "install_optimization_pack",
        ))
    }

    /// Увімкнути/перемкнути живий FS-watcher на активний інстанс.
    async fn watch_active_instance(&self, _instance_id: Option<InstanceId>) -> CoreResult<()> {
        Ok(())
    }

    /// Видалити конкретний мод із локальної мод-бази `store/mods/`.
    async fn remove_stored_mod(&self, _sha256: String) -> CoreResult<()> {
        Ok(())
    }

    /// Видалити всі невикористовувані (`used_by == 0`) моди з локальної мод-бази.
    async fn prune_unused_stored_mods(&self) -> CoreResult<usize> {
        Ok(0)
    }
}

/// Порт синхронізації модів між хостом і гравцями (Фаза 3).
#[async_trait]
pub trait ModSyncPort: Send + Sync {
    async fn compute_diff(
        &self,
        instance_id: InstanceId,
        host: NodeId,
        manifest: Option<SyncManifest>,
    ) -> CoreResult<SyncPlan>;

    async fn execute_sync(&self, plan_id: SyncPlanId) -> CoreResult<InstanceId>;

    async fn rollback_sync(&self, instance_id: InstanceId) -> CoreResult<()>;

    async fn generate_manifest(
        &self,
        _instance_id: InstanceId,
    ) -> CoreResult<(SyncManifest, String)> {
        Err(crate::error::CoreError::NotImplemented("generate_manifest"))
    }

    async fn attach_sink(&self, _sink: crate::runtime::EventSink) -> CoreResult<()> {
        Ok(())
    }
}

/// Порт друзів, Presence, тунелів та хостингу LAN-світів (Фаза 4).
#[async_trait]
pub trait SocialNetPort: Send + Sync {
    async fn add_friend(&self, code: FriendCode) -> CoreResult<()>;

    async fn remove_friend(&self, node_id: NodeId) -> CoreResult<()>;

    async fn host_world(
        &self,
        instance_id: InstanceId,
        lan_port: u16,
        access: AccessMode,
    ) -> CoreResult<OpenWorld>;

    async fn stop_hosting(&self, session_id: WorldSessionId) -> CoreResult<()>;

    async fn join_friend_world(
        &self,
        friend: NodeId,
        session_id: WorldSessionId,
        instance_id: Option<InstanceId>,
    ) -> CoreResult<()>;

    async fn get_identity_and_friends(
        &self,
    ) -> CoreResult<(FriendCode, Vec<crate::model::FriendNode>)> {
        Ok((FriendCode("EXM-0000-0000".into()), Vec::new()))
    }

    async fn join_by_invite_code(&self, _invite_code: String) -> CoreResult<(u16, String)> {
        Err(crate::error::CoreError::NotImplemented("join_by_invite_code"))
    }

    async fn attach_sink(&self, _sink: crate::runtime::EventSink) -> CoreResult<()> {
        Ok(())
    }
}

/// Порт виділених серверів Minecraft (Фаза 5).
#[async_trait]
pub trait ServerPort: Send + Sync {
    async fn create_server_from_instance(
        &self,
        instance_id: InstanceId,
        name: String,
    ) -> CoreResult<ServerConfig>;

    async fn start_server(&self, server_id: ServerId) -> CoreResult<()>;

    async fn stop_server(&self, server_id: ServerId) -> CoreResult<()>;

    async fn send_server_command(&self, server_id: ServerId, line: String) -> CoreResult<()>;

    async fn list_servers(&self) -> CoreResult<Vec<ServerConfig>> {
        Ok(Vec::new())
    }

    async fn attach_sink(&self, _sink: crate::runtime::EventSink) -> CoreResult<()> {
        Ok(())
    }
}
