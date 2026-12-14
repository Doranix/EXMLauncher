//! Розташування директорій даних EXMLauncher.

use std::path::PathBuf;

use directories::ProjectDirs;

use crate::error::{CoreError, CoreResult};

/// Назва каталогу для portable-режиму поруч із виконуваним файлом.
pub const PORTABLE_DIR_NAME: &str = "UserData";

/// Шляхи до основних директорій та файлів даних лаунчера.
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub is_portable: bool,
}

impl AppPaths {
    /// Визначити кореневу директорію даних:
    /// 1. Якщо поруч із бінарником існує папка `UserData/`, використовується вона (portable-режим).
    /// 2. Інакше — стандартна директорія локальних даних ОС (`directories::ProjectDirs`).
    pub fn discover() -> CoreResult<Self> {
        if let Ok(exe_path) = std::env::current_exe()
            && let Some(exe_dir) = exe_path.parent()
        {
            let portable = exe_dir.join(PORTABLE_DIR_NAME);
            if portable.is_dir() {
                return Ok(Self {
                    data_dir: portable,
                    is_portable: true,
                });
            }
        }

        let dir = ProjectDirs::from("org", "exm", "EXMLauncher")
            .map(|p| p.data_local_dir().to_path_buf())
            .ok_or_else(|| CoreError::Internal("не вдалося визначити data_dir".into()))?;

        Ok(Self {
            data_dir: dir,
            is_portable: false,
        })
    }

    /// Створити набір шляхів від заданого кореня (зручно для portable-режиму і тестів).
    pub fn from_root(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            is_portable: false,
        }
    }

    pub fn config_file(&self) -> PathBuf {
        self.data_dir.join("config.toml")
    }

    pub fn accounts_file(&self) -> PathBuf {
        self.data_dir.join("accounts.json")
    }

    pub fn secrets_fallback_file(&self) -> PathBuf {
        self.data_dir.join(".secrets.json")
    }

    pub fn instances_dir(&self) -> PathBuf {
        self.data_dir.join("instances")
    }

    pub fn libraries_dir(&self) -> PathBuf {
        self.data_dir.join("libraries")
    }

    pub fn assets_dir(&self) -> PathBuf {
        self.data_dir.join("assets")
    }

    pub fn java_dir(&self) -> PathBuf {
        self.data_dir.join("java")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.data_dir.join("cache")
    }

    pub fn meta_dir(&self) -> PathBuf {
        self.data_dir.join("meta")
    }

    pub fn store_dir(&self) -> PathBuf {
        self.data_dir.join("store")
    }

    pub fn mod_store_dir(&self) -> PathBuf {
        self.store_dir().join("mods")
    }

    pub fn servers_dir(&self) -> PathBuf {
        self.data_dir.join("servers")
    }

    pub fn icons_dir(&self) -> PathBuf {
        self.data_dir.join("icons")
    }

    pub fn skins_dir(&self) -> PathBuf {
        self.data_dir.join("skins")
    }

    pub fn capes_dir(&self) -> PathBuf {
        self.data_dir.join("capes")
    }

    pub fn skins_index_file(&self) -> PathBuf {
        self.skins_dir().join("wardrobe.json")
    }

    pub fn authlib_injector_jar(&self) -> PathBuf {
        self.libraries_dir()
            .join("moe")
            .join("yushi")
            .join("authlib-injector")
            .join("authlib-injector.jar")
    }

    pub fn hdskins_agent_jar(&self) -> PathBuf {
        self.libraries_dir()
            .join("org")
            .join("exm")
            .join("exm-hdskins-agent.jar")
    }

    /// Каталог портативних інструментів (наприклад, завантажений MangoHud).
    pub fn tools_dir(&self) -> PathBuf {
        self.data_dir.join("tools")
    }

    /// Асинхронно створює базову ієрархію директорій даних, якщо вони відсутні.
    pub async fn ensure_layout(&self) -> CoreResult<()> {
        let dirs = [
            self.data_dir.clone(),
            self.instances_dir(),
            self.libraries_dir(),
            self.assets_dir(),
            self.java_dir(),
            self.cache_dir(),
            self.meta_dir(),
            self.mod_store_dir(),
            self.servers_dir(),
            self.icons_dir(),
            self.skins_dir(),
            self.capes_dir(),
        ];

        for dir in dirs {
            tokio::fs::create_dir_all(&dir)
                .await
                .map_err(|e| CoreError::io(&dir, e))?;
        }

        Ok(())
    }
}
