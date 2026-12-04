//! Layanan bersama antara thread UI dan thread engine.
//!
//! `Services` tidak bisa diubah setelah dibuat; perubahan settings membuat
//! `Services` baru (lihat `AppModel::save_settings`).

use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result, anyhow};
use mca_core::engine::Engine;
use mca_core::manifest::AuthManifest;
use mca_core::paths::AppPaths;
use mca_core::settings::Settings;
use mca_core::store::ProfileStore;
use mca_core::{EngineError, Profile};

pub struct Services {
    pub paths: AppPaths,
    pub settings: Settings,
    pub manifest: AuthManifest,
    pub sys: mca_platform::System,
    /// Satu operasi engine sekaligus di dalam aplikasi. Antar proses (CLI) dijaga
    /// oleh `SwitchLock` di engine.
    pub op: Arc<Mutex<()>>,
}

impl Services {
    pub fn load() -> Result<Arc<Self>> {
        let paths = mca_platform::paths::app_paths();
        paths
            .ensure()
            .with_context(|| format!("membuat {}", paths.root.display()))?;
        let settings = Settings::load(&paths.settings()).map_err(|e| anyhow!(e))?;
        Self::with_settings(paths, settings, Arc::new(Mutex::new(())))
    }

    pub fn with_settings(
        paths: AppPaths,
        settings: Settings,
        op: Arc<Mutex<()>>,
    ) -> Result<Arc<Self>> {
        let manifest = AuthManifest::load(&paths.manifest_override())?;
        Ok(Arc::new(Services {
            paths,
            settings,
            manifest,
            sys: mca_platform::system(),
            op,
        }))
    }

    pub fn engine(&self) -> Engine<'_> {
        let mut e = Engine::new(
            &self.paths,
            &self.settings,
            &self.manifest,
            &*self.sys.host,
            &*self.sys.keys,
        );
        e.cli = Some(&*self.sys.cli);
        e.secrets = Some(&*self.sys.secrets);
        e
    }

    pub fn store(&self) -> Result<ProfileStore, EngineError> {
        ProfileStore::load(&self.paths)
    }
}

/// Kondisi terbaru yang ditampilkan UI. Dihitung di thread latar (membaca proses dan file).
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub profiles: Vec<Profile>,
    pub status: mca_core::engine::LiveStatus,
    pub load_error: Option<String>,
}

impl Snapshot {
    pub fn compute(svc: &Services) -> Snapshot {
        match svc.store() {
            Ok(store) => {
                let status = svc.engine().status(&store);
                Snapshot {
                    profiles: store.list().to_vec(),
                    status,
                    load_error: None,
                }
            }
            Err(e) => Snapshot {
                load_error: Some(e.to_string()),
                ..Default::default()
            },
        }
    }

    /// Kunci perbandingan murah untuk watcher (LiveStatus tidak `PartialEq`).
    pub fn same_as(&self, other: &Snapshot) -> bool {
        self.profiles == other.profiles
            && self.load_error == other.load_error
            && format!("{:?}", self.status) == format!("{:?}", other.status)
    }

    pub fn get(&self, id: mca_core::ProfileId) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn is_running_parallel(&self, id: mca_core::ProfileId) -> bool {
        self.status.parallel_running.contains(&id)
    }
}
