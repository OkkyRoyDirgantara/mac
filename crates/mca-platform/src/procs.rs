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

/// Whether `pid` still runs (a zombie counts as gone). Cheaper than a full [`snapshot`].
pub fn is_alive(pid: u32) -> bool {
    let Ok(mut sys) = System::new() else {
        return false;
    };
    let pid = sysinfo::Pid::from_u32(pid);
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing(),
    );
    sys.process(pid)
        .is_some_and(|p| p.status() != sysinfo::ProcessStatus::Zombie)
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

/// Crash reporter shipped inside the install folder. On macOS `chrome_crashpad_handler` is a
/// separate executable that runs without `--type=` and is re-parented to launchd (pid 1), one
/// per Claude instance. It is not a Claude window and cannot be asked to quit.
fn is_crash_handler(p: &Proc) -> bool {
    p.exe.as_deref().and_then(Path::file_name).is_some_and(|n| {
        n.to_string_lossy()
            .to_lowercase()
            .contains("crashpad_handler")
    })
}

/// Claude Desktop main processes of the install in `install_dir`.
///
/// `main_exe`: the app's main executable, when it is known exactly (macOS:
/// `Claude.app/Contents/MacOS/Claude`). A macOS bundle keeps all its helpers inside the
/// install folder (`Contents/Frameworks/…`), so there only that one file counts as Claude.
pub fn claude_instances(
    procs: &[Proc],
    install_dir: &Path,
    main_exe: Option<&Path>,
) -> Vec<ClaudeInstance> {
    let main_exe = main_exe.map(normalize_for_compare);
    let is_main = |p: &Proc| {
        p.exe.as_deref().is_some_and(|e| {
            is_under(e, install_dir)
                && main_exe
                    .as_deref()
                    .is_none_or(|m| normalize_for_compare(e) == m)
        }) && !p.cmd.iter().any(|a| a.starts_with("--type="))
            && !is_crash_handler(p)
    };
    procs
        .iter()
        .filter(|p| is_main(p))
        .filter(|p| {
            // Child processes with the same exe have a parent that is itself a Claude main
            // process.
            !p.parent
                .is_some_and(|pp| procs.iter().any(|q| q.pid == pp && is_main(q)))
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
        let inst = claude_instances(&sample(), Path::new(INSTALL), None);
        let pids: Vec<_> = inst.iter().map(|i| i.pid).collect();
        assert_eq!(pids, vec![20, 30]);
        assert_eq!(inst[0].data_dir, None);
        assert!(inst[1].data_dir.as_ref().unwrap().ends_with("instances/a"));
    }

    const MAC_APP: &str = "/Applications/Claude.app";
    const MAC_EXE: &str = "/Applications/Claude.app/Contents/MacOS/Claude";
    const MAC_CRASHPAD: &str = "/Applications/Claude.app/Contents/Frameworks/Electron Framework.framework/Helpers/chrome_crashpad_handler";
    const MAC_PROFILE: &str = "/Users/u/Library/Application Support/MultiAccountClaude/instances/a";

    /// Process tree of Claude Desktop 18.19841.1 on macOS (observed), plus a Launcher profile.
    fn mac_sample() -> Vec<Proc> {
        let helper = "/Applications/Claude.app/Contents/Frameworks/Claude Helper.app/Contents/MacOS/Claude Helper";
        let renderer = "/Applications/Claude.app/Contents/Frameworks/Claude Helper (Renderer).app/Contents/MacOS/Claude Helper (Renderer)";
        let profile_arg = format!("--user-data-dir={MAC_PROFILE}");
        let profile_db = format!("--database={MAC_PROFILE}/Crashpad");
        vec![
            // Default instance + its crash reporter (re-parented to launchd, no --type=)
            proc(100, Some(1), "Claude", MAC_EXE, &[MAC_EXE]),
            proc(
                101,
                Some(1),
                "chrome_crashpad_handler",
                MAC_CRASHPAD,
                &[
                    MAC_CRASHPAD,
                    "--no-rate-limit",
                    "--database=/Users/u/Library/Application Support/Claude/Crashpad",
                ],
            ),
            proc(
                102,
                Some(100),
                "Claude Helper",
                helper,
                &[helper, "--type=gpu-process"],
            ),
            proc(
                103,
                Some(100),
                "Claude Helper (Renderer)",
                renderer,
                &[renderer, "--type=renderer"],
            ),
            // Launcher profile + its own crash reporter
            proc(200, Some(1), "Claude", MAC_EXE, &[MAC_EXE, &profile_arg]),
            proc(
                201,
                Some(1),
                "chrome_crashpad_handler",
                MAC_CRASHPAD,
                &[MAC_CRASHPAD, &profile_db],
            ),
            // Claude Code CLI
            proc(
                300,
                Some(1),
                "claude",
                "/Users/u/.local/bin/claude",
                &["claude"],
            ),
        ]
    }

    #[test]
    fn mac_crash_reporter_is_not_an_instance() {
        for main_exe in [Some(Path::new(MAC_EXE)), None] {
            let inst = claude_instances(&mac_sample(), Path::new(MAC_APP), main_exe);
            let pids: Vec<_> = inst.iter().map(|i| i.pid).collect();
            assert_eq!(pids, vec![100, 200], "main_exe = {main_exe:?}");
            assert_eq!(inst[0].data_dir, None);
            assert_eq!(inst[1].data_dir.as_deref(), Some(Path::new(MAC_PROFILE)));
        }
    }

    #[test]
    fn mac_only_the_main_executable_counts() {
        // A bundle helper without --type= that outlives Claude must not become "Claude".
        let mut procs = mac_sample();
        let stray = "/Applications/Claude.app/Contents/Resources/bin/some-helper";
        procs.push(proc(400, Some(1), "some-helper", stray, &[stray]));
        let pids: Vec<_> = claude_instances(&procs, Path::new(MAC_APP), Some(Path::new(MAC_EXE)))
            .iter()
            .map(|i| i.pid)
            .collect();
        assert_eq!(pids, vec![100, 200]);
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
