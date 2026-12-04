//! Process matching (cross-platform, via `sysinfo`).
//!
//! Claude Desktop = the main process (without `--type=`) whose exe lives in the Claude
//! Desktop install folder. The Claude Code CLI also uses the name `claude.exe`, so the
//! process name is **never** used to recognize Desktop.

use std::path::{Path, PathBuf};

use mca_core::fsutil::normalize_for_compare;
use mca_core::host::{ClaudeInstance, ProcInfo};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

#[derive(Clone, Debug)]
pub struct Proc {
    pub pid: u32,
    pub parent: Option<u32>,
    pub name: String,
    pub exe: Option<PathBuf>,
    pub cmd: Vec<String>,
    pub start_time: u64,
}

pub fn snapshot() -> Vec<Proc> {
    let Ok(mut sys) = System::new() else {
        return vec![];
    };
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_exe(UpdateKind::Always)
            .with_cmd(UpdateKind::Always),
    );
    sys.processes()
        .values()
        .map(|p| Proc {
            pid: p.pid().as_u32(),
            parent: p.parent().map(|x| x.as_u32()),
            name: p.name().to_string_lossy().into_owned(),
            exe: p.exe().map(Path::to_path_buf),
            cmd: p
                .cmd()
                .iter()
                .map(|s| s.to_string_lossy().into_owned())
                .collect(),
            start_time: p.start_time(),
        })
        .collect()
}

pub fn is_under(path: &Path, dir: &Path) -> bool {
    let p = normalize_for_compare(path);
    let d = normalize_for_compare(dir);
    !d.is_empty() && p.starts_with(&d) && p[d.len()..].starts_with('/')
}

/// The `--user-data-dir` value from the arguments (`--user-data-dir=X` or `--user-data-dir X`).
pub fn user_data_dir_arg(cmd: &[String]) -> Option<PathBuf> {
    let mut it = cmd.iter();
    while let Some(a) = it.next() {
        if let Some(v) = a.strip_prefix("--user-data-dir=") {
            return Some(PathBuf::from(v.trim_matches('"')));
        }
        if a == "--user-data-dir" {
            return it.next().map(|v| PathBuf::from(v.trim_matches('"')));
        }
    }
    None
}

/// Claude Desktop main processes of the install in `install_dir`.
pub fn claude_instances(procs: &[Proc], install_dir: &Path) -> Vec<ClaudeInstance> {
    procs
        .iter()
        .filter(|p| p.exe.as_deref().is_some_and(|e| is_under(e, install_dir)))
        .filter(|p| !p.cmd.iter().any(|a| a.starts_with("--type=")))
        .filter(|p| {
            // Child processes with the same exe (e.g. crashpad) have a parent from the same
            // install.
            !p.parent.is_some_and(|pp| {
                procs.iter().any(|q| {
                    q.pid == pp
                        && q.exe.as_deref().is_some_and(|e| is_under(e, install_dir))
                        && !q.cmd.iter().any(|a| a.starts_with("--type="))
                })
            })
        })
        .map(|p| ClaudeInstance {
            pid: p.pid,
            started_at: p.start_time,
            data_dir: user_data_dir_arg(&p.cmd),
        })
        .collect()
}

/// All pids in the process tree of `root` (including `root`).
pub fn tree(procs: &[Proc], root: u32) -> Vec<u32> {
    let mut out = vec![root];
    let mut i = 0;
    while i < out.len() {
        let cur = out[i];
        out.extend(
            procs
                .iter()
                .filter(|p| p.parent == Some(cur) && p.pid != cur)
                .map(|p| p.pid),
        );
        i += 1;
        if out.len() > 4096 {
            break;
        }
    }
    out
}

/// Claude Code processes: the native CLI (`claude`/`claude.exe` outside the Desktop install
/// folder) and the npm version (`node … claude-code`), including ones Desktop launches from
/// its data dir.
pub fn claude_code_processes(procs: &[Proc], desktop_install_dirs: &[PathBuf]) -> Vec<ProcInfo> {
    let me = std::process::id();
    procs
        .iter()
        .filter(|p| p.pid != me)
        .filter(|p| {
            let name = p.name.to_lowercase();
            let native = (name == "claude" || name == "claude.exe")
                && !p
                    .exe
                    .as_deref()
                    .is_some_and(|e| desktop_install_dirs.iter().any(|d| is_under(e, d)));
            let npm = (name == "node" || name == "node.exe")
                && p.cmd.iter().any(|a| {
                    let a = a.to_lowercase().replace('\\', "/");
                    a.contains("@anthropic-ai/claude-code") || a.contains("/claude-code/cli")
                });
            native || npm
        })
        .map(|p| ProcInfo {
            pid: p.pid,
            name: p.name.clone(),
            exe: p.exe.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, parent: Option<u32>, name: &str, exe: &str, cmd: &[&str]) -> Proc {
        Proc {
            pid,
            parent,
            name: name.into(),
            exe: Some(PathBuf::from(exe)),
            cmd: cmd.iter().map(|s| s.to_string()).collect(),
            start_time: 1,
        }
    }

    const INSTALL: &str = "C:/Program Files/WindowsApps/Claude_6.28899.6.0_x64__pzs8sxrjxfjjc";

    fn sample() -> Vec<Proc> {
        let exe = format!("{INSTALL}/app/claude.exe");
        vec![
            // Claude Code CLI with the same name, in ~/.local/bin
            proc(
                10,
                None,
                "claude.exe",
                "C:/Users/u/.local/bin/claude.exe",
                &["claude"],
            ),
            // Desktop main process (default)
            proc(20, Some(1), "claude.exe", &exe, &[&exe]),
            proc(21, Some(20), "claude.exe", &exe, &[&exe, "--type=renderer"]),
            proc(
                22,
                Some(20),
                "claude.exe",
                &exe,
                &[&exe, "--type=gpu-process"],
            ),
            // Parallel instance
            proc(
                30,
                Some(1),
                "claude.exe",
                &exe,
                &[
                    &exe,
                    "--user-data-dir=C:/Users/u/AppData/Roaming/MultiAccountClaude/instances/a",
                ],
            ),
            // Claude Code launched by Desktop from its data dir
            proc(
                40,
                Some(20),
                "claude.exe",
                "C:/Users/u/AppData/Local/Claude-Data/claude_pzs8sxrjxfjjc/claude-code/2.1/claude.exe",
                &["claude"],
            ),
            // npm
            proc(
                50,
                None,
                "node.exe",
                "C:/nodejs/node.exe",
                &[
                    "node",
                    "C:\\npm\\node_modules\\@anthropic-ai\\claude-code\\cli.js",
                ],
            ),
            proc(
                60,
                None,
                "node.exe",
                "C:/nodejs/node.exe",
                &["node", "server.js"],
            ),
        ]
    }

    #[test]
    fn desktop_matched_by_path_not_name() {
        let inst = claude_instances(&sample(), Path::new(INSTALL));
        let pids: Vec<_> = inst.iter().map(|i| i.pid).collect();
        assert_eq!(pids, vec![20, 30]);
        assert_eq!(inst[0].data_dir, None);
        assert!(inst[1].data_dir.as_ref().unwrap().ends_with("instances/a"));
    }

    #[test]
    fn claude_code_detection() {
        let cc = claude_code_processes(&sample(), &[PathBuf::from(INSTALL)]);
        let pids: Vec<_> = cc.iter().map(|p| p.pid).collect();
        assert_eq!(pids, vec![10, 40, 50]);
    }

    #[test]
    fn process_tree() {
        let mut t = tree(&sample(), 20);
        t.sort();
        assert_eq!(t, vec![20, 21, 22, 40]);
    }

    #[test]
    fn under_requires_separator() {
        assert!(is_under(Path::new("C:/a/b/c.exe"), Path::new("C:/a/b")));
        assert!(!is_under(Path::new("C:/a/bc/c.exe"), Path::new("C:/a/b")));
    }

    #[test]
    fn user_data_dir_forms() {
        assert_eq!(
            user_data_dir_arg(&["x".into(), "--user-data-dir".into(), "\"D:/a\"".into()]),
            Some(PathBuf::from("D:/a"))
        );
        assert_eq!(
            user_data_dir_arg(&["--user-data-dir=D:/b".into()]),
            Some(PathBuf::from("D:/b"))
        );
        assert_eq!(user_data_dir_arg(&["x".into()]), None);
    }
}
