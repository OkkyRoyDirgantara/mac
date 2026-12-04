//! Profile storage (`profiles/<id>/profile.toml`) with a unique account UUID invariant.

use chrono::Utc;

use crate::error::EngineError;
use crate::fsutil;
use crate::model::{AccountUuid, Profile, ProfileColor, ProfileId, ProfileStatus};
use crate::paths::AppPaths;

#[derive(Debug)]
pub struct ProfileStore {
    paths: AppPaths,
    profiles: Vec<Profile>,
}

fn store_err(e: impl std::fmt::Display) -> EngineError {
    EngineError::Store(e.to_string())
}

impl ProfileStore {
    pub fn load(paths: &AppPaths) -> Result<Self, EngineError> {
        let mut profiles = Vec::new();
        let dir = paths.profiles_dir();
        if dir.is_dir() {
            for entry in std::fs::read_dir(&dir).map_err(store_err)? {
                let entry = entry.map_err(store_err)?;
                let toml_path = entry.path().join("profile.toml");
                if !toml_path.is_file() {
                    continue;
                }
                // Repair an interrupted vault swap before use.
                let _ = crate::vault::repair(&entry.path().join("vault"));
                let text = std::fs::read_to_string(&toml_path).map_err(store_err)?;
                match toml::from_str::<Profile>(&text) {
                    Ok(p) => profiles.push(p),
                    Err(e) => {
                        tracing::warn!(path = %toml_path.display(), "profile.toml is broken: {e}")
                    }
                }
            }
        }
        profiles.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.name.cmp(&b.name)));
        let store = ProfileStore {
            paths: paths.clone(),
            profiles,
        };
        store.check_unique()?;
        Ok(store)
    }

    pub fn reload(&mut self) -> Result<(), EngineError> {
        *self = Self::load(&self.paths)?;
        Ok(())
    }

    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    pub fn list(&self) -> &[Profile] {
        &self.profiles
    }

    pub fn get(&self, id: ProfileId) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn require(&self, id: ProfileId) -> Result<&Profile, EngineError> {
        self.get(id)
            .ok_or_else(|| EngineError::NoProfile(id.to_string()))
    }

    pub fn find_by_uuid(&self, uuid: &AccountUuid) -> Option<&Profile> {
        self.profiles
            .iter()
            .find(|p| p.account_uuid.as_ref() == Some(uuid))
    }

    /// Find by name (case-insensitive), id prefix, or position number (1-based).
    pub fn find(&self, query: &str) -> Option<&Profile> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        if let Some(p) = self
            .profiles
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(q))
        {
            return Some(p);
        }
        if let Ok(n) = q.parse::<usize>()
            && n >= 1
            && n <= self.profiles.len()
        {
            return Some(&self.profiles[n - 1]);
        }
        let ql = q.to_lowercase();
        let by_id: Vec<_> = self
            .profiles
            .iter()
            .filter(|p| p.id.to_string().starts_with(&ql))
            .collect();
        if by_id.len() == 1 {
            return Some(by_id[0]);
        }
        let by_prefix: Vec<_> = self
            .profiles
            .iter()
            .filter(|p| p.name.to_lowercase().starts_with(&ql))
            .collect();
        (by_prefix.len() == 1).then(|| by_prefix[0])
    }

    /// The most recently used profile (used when the live UUID is empty / logged out).
    pub fn last_used(&self) -> Option<&Profile> {
        self.profiles
            .iter()
            .filter(|p| !p.is_parallel())
            .filter(|p| p.last_used_at.is_some())
            .max_by_key(|p| p.last_used_at)
    }

    pub fn has_vault(&self, id: ProfileId) -> bool {
        crate::vault::exists(&self.paths.vault(id))
    }

    pub fn used_colors(&self) -> Vec<ProfileColor> {
        self.profiles.iter().map(|p| p.color).collect()
    }

    /// Add a new profile. `account_uuid` must not belong to another profile.
    pub fn insert(&mut self, profile: Profile) -> Result<ProfileId, EngineError> {
        if let Some(u) = &profile.account_uuid
            && let Some(other) = self.find_by_uuid(u)
        {
            return Err(EngineError::Store(format!(
                "akun {} sudah tersimpan sebagai profil \"{}\"",
                u.short(),
                other.name
            )));
        }
        if profile.name.trim().is_empty() {
            return Err(EngineError::Store("nama profil kosong".into()));
        }
        let id = profile.id;
        self.write(&profile)?;
        self.profiles.push(profile);
        Ok(id)
    }

    pub fn create(
        &mut self,
        name: &str,
        color: Option<ProfileColor>,
        account_uuid: Option<AccountUuid>,
    ) -> Result<ProfileId, EngineError> {
        let color = color.unwrap_or_else(|| ProfileColor::next_free(&self.used_colors()));
        let mut p = Profile::new(name.trim(), color);
        p.account_uuid = account_uuid;
        self.insert(p)
    }

    /// An `Unsaved` profile for a live UUID that is not yet known.
    pub fn create_unsaved(&mut self, uuid: AccountUuid) -> Result<ProfileId, EngineError> {
        let mut p = Profile::new(
            format!("Akun belum disimpan · {}", &uuid.as_str()[..4]),
            ProfileColor::next_free(&self.used_colors()),
        );
        p.account_uuid = Some(uuid);
        p.status = ProfileStatus::Unsaved;
        self.insert(p)
    }

    /// Modify a profile, then save it. The unique UUID invariant is checked; if violated, the
    /// change is reverted.
    pub fn update(
        &mut self,
        id: ProfileId,
        f: impl FnOnce(&mut Profile),
    ) -> Result<(), EngineError> {
        let idx = self
            .profiles
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| EngineError::NoProfile(id.to_string()))?;
        let before = self.profiles[idx].clone();
        f(&mut self.profiles[idx]);
        self.profiles[idx].id = before.id; // id must not change
        if let Err(e) = self.check_unique() {
            self.profiles[idx] = before;
            return Err(e);
        }
        if self.profiles[idx].name.trim().is_empty() {
            self.profiles[idx] = before;
            return Err(EngineError::Store("nama profil kosong".into()));
        }
        let p = self.profiles[idx].clone();
        self.write(&p)
    }

    pub fn mark_used(&mut self, id: ProfileId) -> Result<(), EngineError> {
        self.update(id, |p| p.last_used_at = Some(Utc::now()))
    }

    pub fn set_status(&mut self, id: ProfileId, status: ProfileStatus) -> Result<(), EngineError> {
        self.update(id, |p| p.status = status)
    }

    /// Delete a profile along with its vault.
    pub fn delete(&mut self, id: ProfileId) -> Result<Profile, EngineError> {
        let idx = self
            .profiles
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| EngineError::NoProfile(id.to_string()))?;
        let dir = self.paths.profile_dir(id);
        fsutil::remove_dir_if_exists(&dir).map_err(store_err)?;
        Ok(self.profiles.remove(idx))
    }

    /// Reorder (for hotkey slots & display): move the profile to position `to`.
    pub fn move_to(&mut self, id: ProfileId, to: usize) -> Result<(), EngineError> {
        let idx = self
            .profiles
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| EngineError::NoProfile(id.to_string()))?;
        let p = self.profiles.remove(idx);
        let to = to.min(self.profiles.len());
        self.profiles.insert(to, p);
        // Persist the order via created_at so it is stable across loads.
        let base = Utc::now() - chrono::Duration::days(3650);
        let ids: Vec<_> = self.profiles.iter().map(|p| p.id).collect();
        for (i, pid) in ids.into_iter().enumerate() {
            self.update(pid, |p| {
                p.created_at = base + chrono::Duration::seconds(i as i64)
            })?;
        }
        Ok(())
    }

    fn write(&self, p: &Profile) -> Result<(), EngineError> {
        let text = toml::to_string_pretty(p).map_err(store_err)?;
        let path = self.paths.profile_toml(p.id);
        fsutil::write_atomic(&path, text.as_bytes()).map_err(store_err)
    }

    fn check_unique(&self) -> Result<(), EngineError> {
        let mut seen = std::collections::HashMap::new();
        for p in &self.profiles {
            if let Some(u) = &p.account_uuid
                && let Some(prev) = seen.insert(u.clone(), &p.name)
            {
                return Err(EngineError::Store(format!(
                    "akun {} dimiliki dua profil (\"{prev}\" dan \"{}\")",
                    u.short(),
                    p.name
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uuid(n: u8) -> AccountUuid {
        AccountUuid::parse(&format!("{n:08x}-0000-4000-8000-000000000000")).unwrap()
    }

    #[test]
    fn unique_account_uuid_is_enforced() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::single(dir.path());
        let mut s = ProfileStore::load(&paths).unwrap();
        let a = s.create("A", None, Some(uuid(1))).unwrap();
        let b = s.create("B", None, Some(uuid(2))).unwrap();
        assert!(s.create("C", None, Some(uuid(1))).is_err());
        assert!(s.update(b, |p| p.account_uuid = Some(uuid(1))).is_err());
        assert_eq!(s.get(b).unwrap().account_uuid, Some(uuid(2)));

        let s2 = ProfileStore::load(&paths).unwrap();
        assert_eq!(s2.list().len(), 2);
        assert_eq!(s2.find("a").unwrap().id, a);
        assert_eq!(s2.find("2").unwrap().id, b);
    }

    #[test]
    fn move_to_reorders_persistently() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::single(dir.path());
        let mut s = ProfileStore::load(&paths).unwrap();
        let _a = s.create("A", None, None).unwrap();
        let b = s.create("B", None, None).unwrap();
        s.move_to(b, 0).unwrap();
        let s2 = ProfileStore::load(&paths).unwrap();
        assert_eq!(s2.list()[0].name, "B");
    }
}
