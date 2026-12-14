use serde::Serialize;
use std::collections::HashSet;
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
use super::paths::CREATE_NO_WINDOW;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct OpenWithApp {
    pub id: String,
    pub label: String,
    pub category: &'static str,
    pub supports_file: bool,
    pub supports_dir: bool,
    pub supports_line: bool,
}

#[derive(Clone)]
struct ResolvedApp {
    info: OpenWithApp,
    executable: Option<PathBuf>,
    kind: AppLaunchKind,
}

#[derive(Clone, Copy)]
enum AppLaunchKind {
    VsCodeLike,
    JetBrains,
    Sublime,
    NotepadPlusPlus,
    Notepad,
    WindowsTerminal,
    PowerShell,
    Explorer,
    SystemDefault,
}

struct AppSpec {
    id: &'static str,
    label: &'static str,
    category: &'static str,
    supports_file: bool,
    supports_dir: bool,
    supports_line: bool,
    kind: AppLaunchKind,
    path_bins: &'static [&'static str],
    win_candidates: &'static [&'static str],
}

const APP_SPECS: &[AppSpec] = &[
    AppSpec {
        id: "vscode",
        label: "VS Code",
        category: "ide",
        supports_file: true,
        supports_dir: true,
        supports_line: true,
        kind: AppLaunchKind::VsCodeLike,
        path_bins: &["code.exe", "code.cmd", "code"],
        win_candidates: &[
            "%LOCALAPPDATA%\\Programs\\Microsoft VS Code\\Code.exe",
            "%ProgramFiles%\\Microsoft VS Code\\Code.exe",
            "%ProgramFiles(x86)%\\Microsoft VS Code\\Code.exe",
        ],
    },
    AppSpec {
        id: "cursor",
        label: "Cursor",
        category: "ide",
        supports_file: true,
        supports_dir: true,
        supports_line: true,
        kind: AppLaunchKind::VsCodeLike,
        path_bins: &["cursor.exe", "cursor.cmd", "cursor"],
        win_candidates: &[
            "%LOCALAPPDATA%\\Programs\\cursor\\Cursor.exe",
            "%LOCALAPPDATA%\\Programs\\Cursor\\Cursor.exe",
            "%ProgramFiles%\\Cursor\\Cursor.exe",
        ],
    },
    AppSpec {
        id: "antigravity",
        label: "Antigravity",
        category: "ide",
        supports_file: true,
        supports_dir: true,
        supports_line: true,
        kind: AppLaunchKind::VsCodeLike,
        path_bins: &["antigravity.exe", "agy.exe", "antigravity.cmd", "agy.cmd"],
        win_candidates: &[
            "%LOCALAPPDATA%\\Programs\\Antigravity\\Antigravity.exe",
            "%LOCALAPPDATA%\\Programs\\antigravity\\Antigravity.exe",
            "%ProgramFiles%\\Antigravity\\Antigravity.exe",
        ],
    },
    AppSpec {
        id: "windsurf",
        label: "Windsurf",
        category: "ide",
        supports_file: true,
        supports_dir: true,
        supports_line: true,
        kind: AppLaunchKind::VsCodeLike,
        path_bins: &["windsurf.exe", "windsurf.cmd", "windsurf"],
        win_candidates: &[
            "%LOCALAPPDATA%\\Programs\\Windsurf\\Windsurf.exe",
            "%ProgramFiles%\\Windsurf\\Windsurf.exe",
        ],
    },
    AppSpec {
        id: "trae",
        label: "Trae",
        category: "ide",
        supports_file: true,
        supports_dir: true,
        supports_line: true,
        kind: AppLaunchKind::VsCodeLike,
        path_bins: &["trae.exe", "trae.cmd", "trae"],
        win_candidates: &[
            "%LOCALAPPDATA%\\Programs\\Trae\\Trae.exe",
            "%LOCALAPPDATA%\\Programs\\Trae CN\\Trae CN.exe",
            "%ProgramFiles%\\Trae\\Trae.exe",
        ],
    },
    AppSpec {
        id: "vscode-insiders",
        label: "VS Code Insiders",
        category: "ide",
        supports_file: true,
        supports_dir: true,
        supports_line: true,
        kind: AppLaunchKind::VsCodeLike,
        path_bins: &["code-insiders.exe", "code-insiders.cmd"],
        win_candidates: &[
            "%LOCALAPPDATA%\\Programs\\Microsoft VS Code Insiders\\Code - Insiders.exe",
            "%ProgramFiles%\\Microsoft VS Code Insiders\\Code - Insiders.exe",
        ],
    },
    AppSpec {
        id: "webstorm",
        label: "WebStorm",
        category: "ide",
        supports_file: true,
        supports_dir: true,
        supports_line: true,
        kind: AppLaunchKind::JetBrains,
        path_bins: &["webstorm64.exe", "webstorm.cmd", "webstorm"],
        win_candidates: &[
            "%LOCALAPPDATA%\\Programs\\WebStorm\\bin\\webstorm64.exe",
        ],
    },
    AppSpec {
        id: "rustrover",
        label: "RustRover",
        category: "ide",
        supports_file: true,
        supports_dir: true,
        supports_line: true,
        kind: AppLaunchKind::JetBrains,
        path_bins: &["rustrover64.exe", "rustrover.cmd", "rustrover"],
        win_candidates: &[
            "%LOCALAPPDATA%\\Programs\\RustRover\\bin\\rustrover64.exe",
        ],
    },
    AppSpec {
        id: "idea",
        label: "IntelliJ IDEA",
        category: "ide",
        supports_file: true,
        supports_dir: true,
        supports_line: true,
        kind: AppLaunchKind::JetBrains,
        path_bins: &["idea64.exe", "idea.cmd", "idea"],
        win_candidates: &[
            "%LOCALAPPDATA%\\Programs\\IntelliJ IDEA Ultimate\\bin\\idea64.exe",
            "%LOCALAPPDATA%\\Programs\\IntelliJ IDEA Community Edition\\bin\\idea64.exe",
        ],
    },
    AppSpec {
        id: "pycharm",
        label: "PyCharm",
        category: "ide",
        supports_file: true,
        supports_dir: true,
        supports_line: true,
        kind: AppLaunchKind::JetBrains,
        path_bins: &["pycharm64.exe", "pycharm.cmd", "pycharm"],
        win_candidates: &[
            "%LOCALAPPDATA%\\Programs\\PyCharm Professional\\bin\\pycharm64.exe",
            "%LOCALAPPDATA%\\Programs\\PyCharm Community Edition\\bin\\pycharm64.exe",
        ],
    },
    AppSpec {
        id: "sublime",
        label: "Sublime Text",
        category: "editor",
        supports_file: true,
        supports_dir: true,
        supports_line: true,
        kind: AppLaunchKind::Sublime,
        path_bins: &["subl.exe", "subl"],
        win_candidates: &[
            "%ProgramFiles%\\Sublime Text\\sublime_text.exe",
            "%ProgramFiles%\\Sublime Text 3\\sublime_text.exe",
        ],
    },
    AppSpec {
        id: "notepadpp",
        label: "Notepad++",
        category: "editor",
        supports_file: true,
        supports_dir: false,
        supports_line: true,
        kind: AppLaunchKind::NotepadPlusPlus,
        path_bins: &["notepad++.exe"],
        win_candidates: &[
            "%ProgramFiles%\\Notepad++\\notepad++.exe",
            "%ProgramFiles(x86)%\\Notepad++\\notepad++.exe",
        ],
    },
    AppSpec {
        id: "notepad",
        label: "记事本",
        category: "editor",
        supports_file: true,
        supports_dir: false,
        supports_line: false,
        kind: AppLaunchKind::Notepad,
        path_bins: &["notepad.exe"],
        win_candidates: &["%SystemRoot%\\System32\\notepad.exe"],
    },
];

fn expand_win_env(template: &str) -> Option<PathBuf> {
    let mut out = template.to_owned();
    for var in ["LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)", "SystemRoot", "USERPROFILE"] {
        let token = format!("%{var}%");
        if out.contains(&token) {
            let val = env::var(var).ok()?;
            out = out.replace(&token, &val);
        }
    }
    Some(PathBuf::from(out))
}

fn find_in_path(bins: &[&str], path_dirs: &[PathBuf]) -> Option<PathBuf> {
    for bin in bins {
        for dir in path_dirs {
            let candidate = dir.join(bin);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn find_jetbrains_program_files(prefix: &str, exe_name: &str) -> Option<PathBuf> {
    let pf = env::var("ProgramFiles").ok()?;
    let jb = PathBuf::from(pf).join("JetBrains");
    let entries = std::fs::read_dir(&jb).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.to_ascii_lowercase().starts_with(prefix) {
            let exe = entry.path().join("bin").join(exe_name);
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    None
}

fn resolve_all_apps() -> Vec<ResolvedApp> {
    let path_dirs: Vec<PathBuf> = env::var_os("PATH")
        .map(|raw| env::split_paths(&raw).collect())
        .unwrap_or_default();
    let mut out = Vec::new();
    let mut seen_ids = HashSet::new();

    for spec in APP_SPECS {
        let mut found = spec
            .win_candidates
            .iter()
            .filter_map(|tpl| expand_win_env(tpl))
            .find(|p| p.is_file());
        if found.is_none() {
            found = match spec.id {
                "webstorm" => find_jetbrains_program_files("webstorm", "webstorm64.exe"),
                "rustrover" => find_jetbrains_program_files("rustrover", "rustrover64.exe"),
                "idea" => find_jetbrains_program_files("intellij idea", "idea64.exe"),
                "pycharm" => find_jetbrains_program_files("pycharm", "pycharm64.exe"),
                _ => None,
            };
        }
        if found.is_none() {
            found = find_in_path(spec.path_bins, &path_dirs);
        }
        if let Some(exe) = found {
            if seen_ids.insert(spec.id) {
                out.push(ResolvedApp {
                    info: OpenWithApp {
                        id: spec.id.to_owned(),
                        label: spec.label.to_owned(),
                        category: spec.category,
                        supports_file: spec.supports_file,
                        supports_dir: spec.supports_dir,
                        supports_line: spec.supports_line,
                    },
                    executable: Some(exe),
                    kind: spec.kind,
                });
            }
        }
    }

    // Terminal (Windows Terminal preferred, fallback to PowerShell)
    if let Some(wt) = find_in_path(&["wt.exe"], &path_dirs).or_else(|| {
        expand_win_env("%LOCALAPPDATA%\\Microsoft\\WindowsApps\\wt.exe").filter(|p| p.is_file())
    }) {
        out.push(ResolvedApp {
            info: OpenWithApp {
                id: "terminal".to_owned(),
                label: "Windows 终端".to_owned(),
                category: "tool",
                supports_file: true,
                supports_dir: true,
                supports_line: false,
            },
            executable: Some(wt),
            kind: AppLaunchKind::WindowsTerminal,
        });
    } else if let Some(ps) = find_in_path(&["pwsh.exe", "powershell.exe"], &path_dirs)
        .or_else(|| expand_win_env("%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe").filter(|p| p.is_file()))
    {
        out.push(ResolvedApp {
            info: OpenWithApp {
                id: "terminal".to_owned(),
                label: "PowerShell 终端".to_owned(),
                category: "tool",
                supports_file: true,
                supports_dir: true,
                supports_line: false,
            },
            executable: Some(ps),
            kind: AppLaunchKind::PowerShell,
        });
    }

    // Reveal in File Explorer
    out.push(ResolvedApp {
        info: OpenWithApp {
            id: "explorer".to_owned(),
            label: "资源管理器".to_owned(),
            category: "system",
            supports_file: true,
            supports_dir: true,
            supports_line: false,
        },
        executable: expand_win_env("%SystemRoot%\\explorer.exe").filter(|p| p.is_file()),
        kind: AppLaunchKind::Explorer,
    });

    // System default association
    out.push(ResolvedApp {
        info: OpenWithApp {
            id: "system".to_owned(),
            label: "系统默认程序".to_owned(),
            category: "system",
            supports_file: true,
            supports_dir: true,
            supports_line: false,
        },
        executable: None,
        kind: AppLaunchKind::SystemDefault,
    });

    out
}

pub fn detect_open_with_apps() -> Vec<OpenWithApp> {
    resolve_all_apps().into_iter().map(|r| r.info).collect()
}

fn strip_verbatim(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| raw.strip_prefix(r"\\?\unc\"))
    {
        PathBuf::from(format!(r"\\{unc}"))
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

/// Returns true when `target` is a non-directory file with an executable, script, or shortcut
/// extension that must NEVER be launched via `ShellExecuteW` / system default handler (P0-3).
pub fn is_blocked_system_open_target(target: &Path) -> bool {
    if target.is_dir() {
        return false;
    }
    let Some(ext) = target.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "exe"
            | "com"
            | "bat"
            | "cmd"
            | "ps1"
            | "psm1"
            | "psd1"
            | "vbs"
            | "vbe"
            | "js"
            | "jse"
            | "wsf"
            | "wsh"
            | "hta"
            | "msi"
            | "msp"
            | "mst"
            | "scr"
            | "pif"
            | "lnk"
            | "url"
            | "reg"
            | "cpl"
            | "jar"
            | "msc"
            | "inf"
            | "appref-ms"
    )
}

fn contains_cmd_metachars(s: &str) -> bool {
    s.chars()
        .any(|c| matches!(c, '%' | '!' | '"' | '\r' | '\n' | '\0' | '&' | '|' | '<' | '>' | '^'))
}

pub fn launch_open_with(app_id: &str, target: &Path, line: Option<u32>) -> Result<bool, String> {
    let clean_target = strip_verbatim(target);
    let is_dir = clean_target.is_dir();
    let is_file = clean_target.is_file();
    if !is_dir && !is_file {
        return Err("PROJECT_PATH_REJECTED".to_owned());
    }
    let resolved = resolve_all_apps()
        .into_iter()
        .find(|app| app.info.id == app_id)
        .ok_or_else(|| "OPEN_WITH_APP_NOT_FOUND".to_owned())?;
    if is_dir && !resolved.info.supports_dir {
        return Err("OPEN_WITH_UNSUPPORTED_TARGET".to_owned());
    }
    if is_file && !resolved.info.supports_file {
        return Err("OPEN_WITH_UNSUPPORTED_TARGET".to_owned());
    }

    if matches!(resolved.kind, AppLaunchKind::SystemDefault) {
        return Ok(false); // Caller delegates to safe system opener (or explorer reveal if blocked)
    }

    let exe = resolved
        .executable
        .ok_or_else(|| "OPEN_WITH_APP_NOT_FOUND".to_owned())?;
    let target_str = clean_target.to_string_lossy().to_string();

    let mut cmd = Command::new(&exe);
    let is_cmd_script = exe
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    if is_cmd_script
        && (contains_cmd_metachars(&target_str)
            || contains_cmd_metachars(&exe.to_string_lossy()))
    {
        return Err("PROJECT_PATH_REJECTED".to_owned());
    }

    match resolved.kind {
        AppLaunchKind::VsCodeLike => {
            if is_file {
                if let Some(ln) = line.filter(|&l| l > 0) {
                    cmd.arg("-g").arg(format!("{target_str}:{ln}"));
                } else {
                    cmd.arg(&target_str);
                }
            } else {
                cmd.arg(&target_str);
            }
        }
        AppLaunchKind::JetBrains => {
            if is_file {
                if let Some(ln) = line.filter(|&l| l > 0) {
                    cmd.arg("--line").arg(ln.to_string());
                }
            }
            cmd.arg(&target_str);
        }
        AppLaunchKind::Sublime => {
            if is_file {
                if let Some(ln) = line.filter(|&l| l > 0) {
                    cmd.arg(format!("{target_str}:{ln}"));
                } else {
                    cmd.arg(&target_str);
                }
            } else {
                cmd.arg(&target_str);
            }
        }
        AppLaunchKind::NotepadPlusPlus => {
            if let Some(ln) = line.filter(|&l| l > 0) {
                cmd.arg(format!("-n{ln}"));
            }
            cmd.arg(&target_str);
        }
        AppLaunchKind::Notepad => {
            cmd.arg(&target_str);
        }
        AppLaunchKind::WindowsTerminal => {
            let dir = if is_dir {
                clean_target.clone()
            } else {
                clean_target.parent().map(Path::to_path_buf).unwrap_or_else(|| clean_target.clone())
            };
            cmd.arg("-d").arg(dir);
        }
        AppLaunchKind::PowerShell => {
            let dir = if is_dir {
                clean_target.clone()
            } else {
                clean_target.parent().map(Path::to_path_buf).unwrap_or_else(|| clean_target.clone())
            };
            cmd.current_dir(dir).arg("-NoExit");
        }
        AppLaunchKind::Explorer => {
            if is_file {
                cmd.arg(format!("/select,{target_str}"));
            } else {
                cmd.arg(&target_str);
            }
        }
        AppLaunchKind::SystemDefault => unreachable!(),
    }

    #[cfg(windows)]
    {
        if is_cmd_script {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
    }

    cmd.spawn().map_err(|_| "OPEN_WITH_LAUNCH_FAILED".to_owned())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_verbatim_preserves_unc_and_strips_drive_prefix() {
        assert_eq!(
            strip_verbatim(Path::new(r"\\?\UNC\server\share\dir\file.txt")),
            PathBuf::from(r"\\server\share\dir\file.txt")
        );
        assert_eq!(
            strip_verbatim(Path::new(r"\\?\C:\repo\README.md")),
            PathBuf::from(r"C:\repo\README.md")
        );
        assert_eq!(
            strip_verbatim(Path::new(r"C:\repo\README.md")),
            PathBuf::from(r"C:\repo\README.md")
        );
    }

    #[test]
    fn contains_cmd_metachars_blocks_delayed_expansion_and_quotes() {
        assert!(contains_cmd_metachars("foo!bar!.txt"));
        assert!(contains_cmd_metachars("foo\"bar.txt"));
        assert!(contains_cmd_metachars("a&calc.exe"));
        assert!(!contains_cmd_metachars(r"C:\Users\demo\my project\file-1.ts"));
    }
}
