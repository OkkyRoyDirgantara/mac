//! Switch write-ahead journal (`state/switch-journal.jsonl`), see `docs/03-architecture.md` §8.7.
//!
//! Every line is fsynced **before** its action runs (`intent`), then marked `done`.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::engine::Step;
use crate::error::EngineError;
use crate::model::ProfileId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpKind {
    Switch,
    AddAccount,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Intent,
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Entry {
    Begin {
        switch_id: String,
        op: OpKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<ProfileId>,
        data_dir: PathBuf,
        layout_id: String,
        snapshot: PathBuf,
        ts: DateTime<Utc>,
    },
    Step {
        step: Step,
        phase: Phase,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner: Option<ProfileId>,
        ts: DateTime<Utc>,
    },
}

/// The journal currently being written.
pub struct Journal {
    path: PathBuf,
    file: File,
}

impl Journal {
    /// Create a new journal. Fails if another journal still exists (pending switch).
    pub fn create(path: &Path, begin: Entry) -> Result<Self, EngineError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    EngineError::PendingRecovery
                } else {
                    EngineError::Journal(format!("{}: {e}", path.display()))
                }
            })?;
        crate::fsutil::sync_dir(path.parent().unwrap_or(Path::new(".")));
        let mut j = Journal {
            path: path.to_path_buf(),
            file,
        };
        j.append(&begin)?;
        Ok(j)
    }

    /// Open an existing journal to continue it (recovery).
    pub fn open_existing(path: &Path) -> Result<Self, EngineError> {
        let file = OpenOptions::new()
            .append(true)
            .open(path)
            .map_err(|e| EngineError::Journal(format!("{}: {e}", path.display())))?;
        Ok(Journal {
            path: path.to_path_buf(),
            file,
        })
    }

    pub fn append(&mut self, entry: &Entry) -> Result<(), EngineError> {
        let mut line =
            serde_json::to_vec(entry).map_err(|e| EngineError::Journal(e.to_string()))?;
        line.push(b'\n');
        self.file
            .write_all(&line)
            .and_then(|_| self.file.sync_data())
            .map_err(|e| EngineError::Journal(format!("{}: {e}", self.path.display())))
    }

    pub fn step(
        &mut self,
        step: Step,
        phase: Phase,
        owner: Option<ProfileId>,
    ) -> Result<(), EngineError> {
        self.append(&Entry::Step {
            step,
            phase,
            owner,
            ts: Utc::now(),
        })
    }

    /// Finished: delete the journal.
    pub fn finish(self) -> Result<(), EngineError> {
        let Journal { path, file } = self;
        drop(file);
        crate::fsutil::remove_file_if_exists(&path)?;
        Ok(())
    }
}

/// Read the journal; a truncated last line (crash during append) is ignored.
pub fn read(path: &Path) -> Result<Option<Vec<Entry>>, EngineError> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(EngineError::Journal(format!("{}: {e}", path.display()))),
    };
    let mut entries = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str::<Entry>(line) {
            Ok(e) => entries.push(e),
            Err(e) => tracing::warn!("journal line ignored: {e}"),
        }
    }
    Ok(Some(entries))
}

/// Journal summary for recovery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub switch_id: String,
    pub op: OpKind,
    pub to: Option<ProfileId>,
    pub data_dir: PathBuf,
    pub layout_id: String,
    pub snapshot: PathBuf,
    pub owner: Option<ProfileId>,
    pub plan: RecoveryPlan,
    pub last_step: Option<(Step, Phase)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryPlan {
    /// Claude's files not touched yet: discard the journal.
    Discard,
    /// Writing to Claude's files was interrupted: restore the snapshot.
    Rollback,
    /// Claude's files are already consistent with the target: continue with Launch/Verify.
    Forward,
}

pub fn analyze(entries: &[Entry]) -> Option<Pending> {
    let Some(Entry::Begin {
        switch_id,
        op,
        to,
        data_dir,
        layout_id,
        snapshot,
        ..
    }) = entries.first()
    else {
        return None;
    };
    let mut intent = std::collections::HashSet::new();
    let mut done = std::collections::HashSet::new();
    let mut owner = None;
    let mut last_step = None;
    for e in entries {
        if let Entry::Step {
            step,
            phase,
            owner: o,
            ..
        } = e
        {
            match phase {
                Phase::Intent => {
                    intent.insert(*step);
                }
                Phase::Done => {
                    done.insert(*step);
                }
            }
            if o.is_some() {
                owner = *o;
            }
            last_step = Some((*step, *phase));
        }
    }
    let writes = [Step::Restore, Step::Clear, Step::Mcp];
    let interrupted = writes
        .iter()
        .any(|s| intent.contains(s) && !done.contains(s));
    let plan = if interrupted {
        RecoveryPlan::Rollback
    } else if done.contains(&Step::Restore) || done.contains(&Step::Clear) {
        RecoveryPlan::Forward
    } else {
        RecoveryPlan::Discard
    };
    Some(Pending {
        switch_id: switch_id.clone(),
        op: *op,
        to: *to,
        data_dir: data_dir.clone(),
        layout_id: layout_id.clone(),
        snapshot: snapshot.clone(),
        owner,
        plan,
        last_step,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn begin() -> Entry {
        Entry::Begin {
            switch_id: "s1".into(),
            op: OpKind::Switch,
            to: Some(ProfileId::new()),
            data_dir: "d".into(),
            layout_id: "l".into(),
            snapshot: "b".into(),
            ts: Utc::now(),
        }
    }

    fn st(step: Step, phase: Phase) -> Entry {
        Entry::Step {
            step,
            phase,
            owner: None,
            ts: Utc::now(),
        }
    }

    #[test]
    fn plans() {
        use Phase::*;
        let base = vec![
            begin(),
            st(Step::Snapshot, Intent),
            st(Step::Snapshot, Done),
        ];
        assert_eq!(analyze(&base).unwrap().plan, RecoveryPlan::Discard);

        let mut r = base.clone();
        r.push(st(Step::Restore, Intent));
        assert_eq!(analyze(&r).unwrap().plan, RecoveryPlan::Rollback);
        r.push(st(Step::Restore, Done));
        assert_eq!(analyze(&r).unwrap().plan, RecoveryPlan::Forward);
        r.push(st(Step::Mcp, Intent));
        assert_eq!(analyze(&r).unwrap().plan, RecoveryPlan::Rollback);
        r.push(st(Step::Mcp, Done));
        r.push(st(Step::Launch, Intent));
        assert_eq!(analyze(&r).unwrap().plan, RecoveryPlan::Forward);
    }

    #[test]
    fn write_and_read_back_with_torn_line() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("j.jsonl");
        let mut j = Journal::create(&p, begin()).unwrap();
        j.step(Step::Snapshot, Phase::Intent, None).unwrap();
        drop(j);
        // simulate a crash during append: last line truncated
        let mut f = OpenOptions::new().append(true).open(&p).unwrap();
        f.write_all(b"{\"kind\":\"step\",\"st").unwrap();
        let entries = read(&p).unwrap().unwrap();
        assert_eq!(entries.len(), 2);
        assert!(matches!(
            Journal::create(&p, begin()),
            Err(EngineError::PendingRecovery)
        ));
    }
}
