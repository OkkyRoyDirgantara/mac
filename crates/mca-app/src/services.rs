//! Services shared between the UI thread and the engine thread.
//!
//! `Services` is immutable once created; a settings change creates a new
//! `Services` (see `AppModel::save_settings`).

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
    /// One engine operation at a time within the app. Across processes (CLI) this is
    /// guarded by `SwitchLock` in the engine.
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

/// The latest state shown by the UI. Computed on a background thread (reads processes and files).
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

    /// Cheap comparison key for the watcher (LiveStatus is not `PartialEq`).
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
