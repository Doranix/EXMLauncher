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
    async fn attach_sink(&self, _sink: crate::task::EventSink) -> CoreResult<()> {
        Ok(())
    }

    /// Підключити спільний `TaskRegistry`, щоб кнопка «Скасувати» та `DeleteInstance` реально переривали завантаження.
    async fn attach_tasks(&self, _tasks: crate::task::TaskRegistry) -> CoreResult<()> {
        Ok(())
    }

    /// Встановити онлайн-модпак із Каталогу (Modrinth / CurseForge / FTB), автоматично створивши інстанс.
    async fn install_online_modpack(
        &self,
        _platform: ContentPlatform,
        _project_id: String,
        _version_id: Option<String>,
        _title: Option<String>,
    ) -> CoreResult<InstanceId> {
        Err(crate::error::CoreError::NotImplemented(
            "install_online_modpack",
        ))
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

    /// Побудувати попередній план пакетного встановлення («Корзина збірки», #22).
    async fn plan_batch_install(
        &self,
        _instance_id: InstanceId,
        _requests: Vec<crate::model::BatchInstallRequestItem>,
    ) -> CoreResult<crate::model::BatchInstallPlan> {
        Err(crate::error::CoreError::NotImplemented("plan_batch_install"))
    }

    /// Виконати підтверджене пакетне встановлення за готовим планом (#22).
    async fn execute_batch_install(
        &self,
        _plan: crate::model::BatchInstallPlan,
    ) -> CoreResult<usize> {
        Err(crate::error::CoreError::NotImplemented(
            "execute_batch_install",
        ))
    }

    /// Побудувати прев'ю плану розумної оптимізації інстансу (#1, #17).
    async fn preview_optimization_plan(
        &self,
        _instance_id: InstanceId,
        _profile: crate::model::OptProfile,
    ) -> CoreResult<crate::model::OptimizationPlan> {
        Err(crate::error::CoreError::NotImplemented(
            "preview_optimization_plan",
        ))
    }

    /// Застосувати план оптимізації та (опційно) патчі конфігів із бекапом `.opt-backup/` (#17).
    async fn apply_optimization_plan(
        &self,
        _instance_id: InstanceId,
        _plan: crate::model::OptimizationPlan,
        _apply_config_patches: bool,
    ) -> CoreResult<(Vec<String>, usize, usize)> {
        Err(crate::error::CoreError::NotImplemented(
            "apply_optimization_plan",
        ))
    }

    /// Відкотити патчі конфігів оптимізатора з `.opt-backup/` (#17).
    async fn restore_optimization_backup(&self, _instance_id: InstanceId) -> CoreResult<usize> {
        Err(crate::error::CoreError::NotImplemented(
            "restore_optimization_backup",
        ))
    }

    /// Знайти рекомендовані аддони, фікси сумісності та пари («Радар Синергії», #21).
    async fn find_mod_synergies(
        &self,
        _query: crate::model::SynergyQuery,
    ) -> CoreResult<Vec<crate::model::SynergySuggestion>> {
        Ok(Vec::new())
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

    async fn attach_sink(&self, _sink: crate::task::EventSink) -> CoreResult<()> {
        Ok(())
    }
}

/// Порт друзів, Presence, тунелів та хостингу LAN-світів (Фаза 4).
#[async_trait]
pub trait SocialNetPort: Send + Sync {
    async fn add_friend(&self, code: FriendCode) -> CoreResult<()>;

    async fn accept_friend_request(&self, _node_id: NodeId) -> CoreResult<()> {
        Ok(())
    }

    async fn reject_friend_request(&self, _node_id: NodeId) -> CoreResult<()> {
        Ok(())
    }

    async fn set_display_name(&self, _name: String) -> CoreResult<()> {
        Ok(())
    }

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

    /// Відкрити глобальний P2P/Relay тунель до світу друга й повернути `(local_port, host_name)`.
    async fn join_friend_world_tunnel(
        &self,
        _friend: NodeId,
        _session_id: WorldSessionId,
    ) -> CoreResult<(u16, String)> {
        Err(crate::error::CoreError::NotImplemented(
            "join_friend_world_tunnel",
        ))
    }

    /// Отримати метадані відкритого світу друга (для Pre-Join Mod Sync Gate, #17).
    async fn get_friend_world(
        &self,
        _friend: NodeId,
        _session_id: WorldSessionId,
    ) -> Option<OpenWorld> {
        None
    }

    /// Автоматично оновити цільовий локальний порт активної хост-сесії після «Open to LAN» у Minecraft (#16).
    async fn update_host_lan_port(&self, _instance_id: InstanceId, _port: u16) -> CoreResult<()> {
        Ok(())
    }

    async fn get_identity_and_friends(
        &self,
    ) -> CoreResult<(FriendCode, Vec<crate::model::FriendNode>)> {
        Ok((FriendCode("EXM-0000-0000".into()), Vec::new()))
    }

    async fn join_by_invite_code(&self, _invite_code: String) -> CoreResult<(u16, String)> {
        Err(crate::error::CoreError::NotImplemented("join_by_invite_code"))
    }

    /// Декодує код запрошення, реєструє P2P-ключ хоста в хабі та повертає `NodeId` хоста (для Pre-Join Mod Sync).
    async fn register_invite_host(&self, _invite_code: &str) -> Option<NodeId> {
        None
    }

    async fn attach_sink(&self, _sink: crate::task::EventSink) -> CoreResult<()> {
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

    async fn attach_sink(&self, _sink: crate::task::EventSink) -> CoreResult<()> {
        Ok(())
    }
}
