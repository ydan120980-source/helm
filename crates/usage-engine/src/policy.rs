use crate::agent_catalog::builtin_agents;
use crate::pathx as path;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;

fn re_rejected_path() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)(^|[/\\])(?:auth|credentials|config|settings|storage)\.(?:json|toml)$").unwrap())
}
fn re_rejected_base() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^(?:auth|credentials|config|settings|storage|tokens?)(?:[._-]|$)").unwrap())
}
fn re_custom_agent() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^custom-[a-f0-9-]{36}$").unwrap())
}
fn re_jsonl_ndjson() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\.(?:jsonl|ndjson)$").unwrap())
}
fn re_slug_jsonl() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9_-]{1,128}\.jsonl$").unwrap())
}
fn re_slug_json() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9_-]{1,128}\.json$").unwrap())
}
fn re_legacy_json() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[\w.-]{1,128}\.json$").unwrap())
}
fn re_mimo_db() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^mimocode(?:[-\w]*)\.db$").unwrap())
}
fn re_gemini_chat() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(?:session-[\w.-]+|[a-f0-9-]{8,})\.(?:json|jsonl)$").unwrap())
}
fn re_csv() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\.csv$").unwrap())
}
fn re_deepseek_session() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^session(?:\.v[1-9]\d*)?\.jsonl(?:\.zstd)?$").unwrap())
}
fn re_opencode_db() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^opencode(?:[-\w]*)\.db$").unwrap())
}

pub struct Audit {
    pub reads: u64,
}

impl Audit {
    pub fn new() -> Self {
        Audit { reads: 0 }
    }
}

pub fn sources() -> Vec<String> {
    builtin_agents().as_object().unwrap().keys().cloned().collect()
}

pub fn labels() -> Value {
    let agents = builtin_agents();
    let mut out = Map::new();
    for (id, meta) in agents.as_object().unwrap() {
        out.insert(id.clone(), meta.get("label").cloned().unwrap_or(Value::Null));
    }
    Value::Object(out)
}

pub fn mtime_ms(meta: &fs::Metadata) -> f64 {
    match meta.modified() {
        Ok(time) => match time.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs() as f64 * 1000.0 + d.subsec_nanos() as f64 / 1e6,
            Err(e) => -(e.duration().as_secs() as f64 * 1000.0 + e.duration().subsec_nanos() as f64 / 1e6),
        },
        Err(_) => f64::NAN,
    }
}

fn home_list_multi(home: &str, env: &HashMap<String, String>, variables: &[&str], fallback: &str) -> Vec<String> {
    let mut result = vec![path::join(&[home, fallback])];
    for variable in variables {
        if let Some(value) = env.get(*variable).filter(|v| !v.is_empty()) {
            if let Ok(local) = local_path(value) {
                if !result.contains(&local) {
                    result.push(local);
                }
            }
        }
    }
    result
}

fn push_unique(list: &mut Vec<String>, item: String) {
    if !list.contains(&item) {
        list.push(item);
    }
}

fn ide_storage_roots(appdata: &str, extension_id: &str) -> Vec<String> {
    let mut result = vec![path::join(&[appdata, "Code", "User", "globalStorage", extension_id, "tasks"])];
    for host in ["Code - Insiders", "Cursor", "Windsurf", "VSCodium"] {
        let candidate = path::join(&[appdata, host, "User", "globalStorage", extension_id, "tasks"]);
        if fs::symlink_metadata(&candidate)
            .map(|m| m.is_dir() && !m.file_type().is_symlink())
            .unwrap_or(false)
        {
            push_unique(&mut result, candidate);
        }
    }
    result
}

pub fn roots(home: &str, env: &HashMap<String, String>) -> Value {
    let codex: Vec<String> = home_list_multi(home, env, &["CODEX_HOME"], ".codex")
        .iter()
        .flat_map(|dir| [path::join(&[dir, "sessions"]), path::join(&[dir, "archived_sessions"])])
        .collect();
    let claude: Vec<String> = home_list_multi(home, env, &["CLAUDE_CONFIG_DIR"], ".claude")
        .iter()
        .flat_map(|dir| [path::join(&[dir, "projects"]), path::join(&[dir, "transcripts"])])
        .collect();
    let appdata = env
        .get("APPDATA")
        .filter(|v| !v.is_empty())
        .and_then(|v| local_path(v).ok())
        .unwrap_or_else(|| path::join(&[home, "AppData", "Roaming"]));
    let xdg_data = home_list_multi(home, env, &["XDG_DATA_HOME"], ".local/share");
    let opencode: Vec<String> = xdg_data.iter().map(|dir| path::join(&[dir, "opencode"])).collect();
    let mimo: Vec<String> = xdg_data.iter().map(|dir| path::join(&[dir, "mimocode"])).collect();
    let gemini: Vec<String> = home_list_multi(home, env, &["GEMINI_CLI_HOME"], ".gemini")
        .iter()
        .map(|dir| path::join(&[dir, "tmp"]))
        .collect();
    let copilot: Vec<String> = home_list_multi(home, env, &["COPILOT_HOME"], ".copilot")
        .iter()
        .map(|dir| path::join(&[dir, "session-state"]))
        .collect();
    let antigravity: Vec<String> = ["antigravity", "antigravity-cli", "antigravity-ide"]
        .iter()
        .map(|product| path::join(&[home, ".gemini", product, "brain"]))
        .collect();
    let mut cline = ide_storage_roots(&appdata, "saoudrizwan.claude-dev");
    push_unique(&mut cline, path::join(&[home, ".cline", "data", "sessions"]));
    if let Some(v) = env.get("CLINE_DATA_DIR").filter(|v| !v.is_empty()) {
        if let Ok(local) = local_path(v) {
            push_unique(&mut cline, path::join(&[&local, "sessions"]));
        }
    }
    if let Some(v) = env.get("CLINE_DIR").filter(|v| !v.is_empty()) {
        if let Ok(local) = local_path(v) {
            push_unique(&mut cline, path::join(&[&local, "data", "sessions"]));
        }
    }
    let pi: Vec<String> = home_list_multi(home, env, &["PI_CODING_AGENT_DIR"], ".pi/agent")
        .iter()
        .map(|dir| path::join(&[dir, "sessions"]))
        .collect();
    let continue_roots: Vec<String> = home_list_multi(home, env, &["CONTINUE_GLOBAL_DIR"], ".continue")
        .iter()
        .map(|dir| path::join(&[dir, "dev_data", "devdata.sqlite"]))
        .collect();
    let mut kilo = ide_storage_roots(&appdata, "kilocode.kilo-code");
    for dir in &xdg_data {
        push_unique(&mut kilo, path::join(&[dir, "kilo", "kilo.db"]));
    }
    let mut qwen: Vec<String> = home_list_multi(home, env, &["QWEN_HOME"], ".qwen")
        .iter()
        .map(|dir| path::join(&[dir, "projects"]))
        .collect();
    if let Some(v) = env.get("QWEN_DATA_DIR").filter(|v| !v.is_empty()) {
        if let Ok(local) = local_path(v) {
            push_unique(&mut qwen, local);
        }
    }
    let mut kimi = vec![path::join(&[home, ".kimi", "sessions"])];
    for dir in home_list_multi(home, env, &["KIMI_CODE_HOME", "KIMI_SHARE_DIR"], ".kimi-code") {
        push_unique(&mut kimi, path::join(&[&dir, "sessions"]));
    }
    let mut qoder = Vec::new();
    for dir in home_list_multi(home, env, &["QODER_CONFIG_DIR"], ".qoder") {
        push_unique(&mut qoder, path::join(&[&dir, "projects"]));
    }
    for dir in home_list_multi(home, env, &["QODERCN_CONFIG_DIR"], ".qoder-cn") {
        push_unique(&mut qoder, path::join(&[&dir, "projects"]));
    }
    push_unique(
        &mut qoder,
        path::join(&[&appdata, "Qoder", "SharedClientCache", "cache", "db", "local.db"]),
    );
    json!({
        "codex": codex,
        "claude": claude,
        "opencode": opencode,
        "workbuddy": [path::join(&[home, ".workbuddy/projects"]), path::join(&[home, ".workbuddy/workbuddy.db"]), path::join(&[home, ".workbuddy-ai/projects"]), path::join(&[home, ".workbuddy-ai/workbuddy.db"])],
        "mimo": mimo,
        "gemini": gemini,
        "cursor": [path::join(&[home, ".cursor/projects"])],
        "zcode": [path::join(&[home, ".zcode/cli/db/db.sqlite"])],
        "deepseek": [path::join(&[home, ".dsh/sessions"]), path::join(&[home, ".dsh/profiles/desktop/sessions"])],
        "antigravity": antigravity,
        "copilot": copilot,
        "cline": cline,
        "pi": pi,
        "continue": continue_roots,
        "kilo": kilo,
        "qwen": qwen,
        "kimi": kimi,
        "qoder": qoder
    })
}

pub fn local_path(value: &str) -> Result<String, String> {
    if !path::is_absolute(value) || value.starts_with("//") || value.starts_with("\\\\") || value.contains('\0') || re_rejected_path().is_match(value) {
        return Err("SOURCE_PATH_REJECTED".to_string());
    }
    Ok(path::resolve(value))
}

pub fn allowed_file(agent: &str, file: &str) -> bool {
    let base = path::basename(file);
    let lower = base.to_ascii_lowercase();
    if re_rejected_base().is_match(&base) {
        return false;
    }
    if re_custom_agent().is_match(agent) {
        return re_jsonl_ndjson().is_match(&base);
    }
    let parts: Vec<&str> = file.split(['/', '\\']).collect();
    let parent = path::basename(&path::dirname(file));
    let grand = path::basename(&path::dirname(&path::dirname(file)));
    match agent {
        "transcript:cline" | "transcript:kilo" => {
            (base == "api_conversation_history.json" && grand == "tasks")
                || (agent == "transcript:cline" && base.ends_with(".messages.json") && base == format!("{parent}.messages.json"))
        }
        "transcript:cursor" => {
            re_slug_jsonl().is_match(&base) && parts.contains(&"agent-transcripts") && parent != "subagents"
        }
        "transcript:cursor-sub" => {
            re_slug_jsonl().is_match(&base) && parent == "subagents" && parts.contains(&"agent-transcripts")
        }
        "transcript:legacy" => re_legacy_json().is_match(&base),
        "transcript:continue-index" => base == "sessions.json",
        "transcript:continue" => base != "sessions.json" && re_slug_json().is_match(&base),
        "pi" => base.ends_with(".jsonl"),
        "continue" => base == "devdata.sqlite",
        "kilo" => base == "kilo.db" || (base == "ui_messages.json" && grand == "tasks"),
        "qwen" => base.ends_with(".jsonl") && parent == "chats",
        "kimi" => base == "wire.jsonl",
        "qoder" => {
            base == "local.db"
                || (base.ends_with(".jsonl")
                    && !base.ends_with(".checkpoints.jsonl")
                    && !(base == "journal.jsonl" && parts.contains(&"subagents")))
        }
        "cline" => (base == "ui_messages.json" && grand == "tasks") || (base.ends_with(".messages.json") && base == format!("{parent}.messages.json")),
        "copilot" => (base == "events.jsonl" && grand == "session-state") || (base.ends_with(".jsonl") && parts.contains(&"otel")),
        "codex" | "claude" => {
            base.ends_with(".jsonl") || base.ends_with(".jsonl.zst") || base.ends_with(".jsonl.zstd")
        }
        "workbuddy" => base.ends_with(".jsonl") || base == "workbuddy.db",
        "mimo" => re_mimo_db().is_match(&base),
        "gemini" => {
            re_gemini_chat().is_match(&base) && parts.contains(&"chats")
        }
        "cursor" => base == "index.db" || lower == "runs.ndjson" || re_csv().is_match(&base),
        "zcode" => base == "db.sqlite",
        "deepseek" => re_deepseek_session().is_match(&base),
        "antigravity" => {
            (base == "transcript_full.jsonl" || base == "transcript.jsonl")
                && parts.len() >= 5
                && parts[parts.len() - 2] == "logs"
                && parts[parts.len() - 3] == ".system_generated"
                && parts[parts.len() - 5] == "brain"
        }
        "opencode" => (base.ends_with(".json") && parts.contains(&"message")) || re_opencode_db().is_match(&base),
        _ => false,
    }
}

pub const DEPTH_LIMIT: usize = 16;
pub const FILES_LIMIT: usize = 100000;
const SKIPPED_DIRECTORIES: [&str; 5] = ["node_modules", ".git", "auth", "credentials", "cache"];

#[derive(Default)]
pub struct Listed {
    pub files: Vec<String>,
    pub limited: bool,
    pub aliased: bool,
    pub unreadable: bool,
}

fn fold(value: String) -> String {
    if cfg!(windows) {
        value.to_lowercase()
    } else {
        value
    }
}

fn realpath(value: &str) -> std::io::Result<String> {
    let resolved = fs::canonicalize(value)?;
    let text = resolved.to_string_lossy().to_string();
    // canonicalize yields \\?\ extended paths on Windows; keep them consistent
    // on both sides of the placement comparison.
    Ok(text)
}

pub fn files_under(agent: &str, root: &str, _audit: &mut Audit, descend: Option<&dyn Fn(&str, &str) -> bool>) -> Result<Listed, String> {
    let root = local_path(root)?;
    let mut output = Listed::default();
    let stat = match fs::symlink_metadata(&root) {
        Ok(stat) => stat,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(output),
        Err(_) => return Err("SOURCE_UNREADABLE".to_string()),
    };
    if stat.file_type().is_symlink() {
        return Err("SOURCE_SYMLINK_REJECTED".to_string());
    }
    let real = realpath(&root).map_err(|_| "SOURCE_UNREADABLE".to_string())?;
    fn walk(output: &mut Listed, agent: &str, root: &str, real: &str, directory: &str, depth: usize, descend: Option<&dyn Fn(&str, &str) -> bool>) -> Result<(), String> {
        if depth > DEPTH_LIMIT {
            output.limited = true;
            return Ok(());
        }
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(_) => {
                if depth == 0 {
                    return Err("SOURCE_UNREADABLE".to_string());
                }
                output.unreadable = true;
                return Ok(());
            }
        };
        let placed = if depth == 0 {
            true
        } else if cfg!(windows) {
            // On Windows, `root` is already canonicalized and every child step rejects
            // symlinks/junctions via `file_type().is_symlink()`, so regular subdirectories
            // cannot escape `real` without paying a per-directory `GetFinalPathNameByHandleW`.
            true
        } else {
            let here = realpath(directory).ok().map(fold);
            here.as_deref() == Some(fold(path::join(&[real, &path::relative(root, directory)])).as_str())
        };
        let mut entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            if output.files.len() >= FILES_LIMIT {
                output.limited = true;
                return Ok(());
            }
            let file_type = match entry.file_type() {
                Ok(t) => t,
                Err(_) => continue,
            };
            if file_type.is_symlink() {
                continue;
            }
            let full = path::join(&[directory, &entry.file_name().to_string_lossy()]);
            if file_type.is_dir() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !SKIPPED_DIRECTORIES.contains(&name.as_str()) && descend.map(|f| f(directory, &name)).unwrap_or(true) {
                    walk(output, agent, root, real, &full, depth + 1, descend)?;
                }
            } else if file_type.is_file() && allowed_file(agent, &full) {
                if placed {
                    output.files.push(full);
                } else {
                    output.aliased = true;
                }
            }
        }
        Ok(())
    }
    if stat.is_dir() {
        walk(&mut output, agent, &root, &real, &root, 0, descend)?;
    } else if stat.is_file() && allowed_file(agent, &root) {
        output.files.push(root);
    }
    Ok(output)
}

pub fn read_bytes(file: &str, audit: &mut Audit) -> Result<Vec<u8>, String> {
    const MAX_SOURCE_BYTES: usize = 512 * 1024 * 1024;
    let stat = fs::symlink_metadata(file).map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    if !stat.is_file() || stat.file_type().is_symlink() || stat.len() > MAX_SOURCE_BYTES as u64 {
        return Err("SOURCE_SIZE_OR_LINK".to_string());
    }
    let mut handle = fs::File::open(file).map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    audit.reads += 1;
    let mut bytes = Vec::new();
    (&mut handle)
        .take((MAX_SOURCE_BYTES as u64) + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err("SOURCE_SIZE_OR_LINK".to_string());
    }
    let after = handle.metadata().map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    if stat.len() != after.len() || mtime_ms(&stat) != mtime_ms(&after) {
        return Err("SOURCE_BUSY".to_string());
    }
    Ok(bytes)
}

pub fn project_root(file: &str, audit: &mut Audit) -> Option<String> {
    let parts: Vec<&str> = file.split(['/', '\\']).collect();
    let at = parts.iter().rposition(|p| *p == "chats")?;
    if at < 1 {
        return None;
    }
    let mut target_parts = parts[..at].to_vec();
    target_parts.push(".project_root");
    let target = target_parts.join("\\");
    let stat = fs::symlink_metadata(&target).ok()?;
    if !stat.is_file() || stat.file_type().is_symlink() || stat.len() > 4096 {
        return None;
    }
    let bytes = read_bytes(&target, audit).ok()?;
    Some(String::from_utf8_lossy(&bytes).trim().to_string())
}

pub fn thread_indexes(roots: &[String]) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    for root in roots {
        let base = path::basename(root);
        if base == "sessions" || base == "archived_sessions" {
            let target = path::join(&[&path::dirname(root), "session_index.jsonl"]);
            if !files.contains(&target) {
                files.push(target);
            }
        }
    }
    files
}

/// Highest-generation `state_<N>.sqlite` per Codex home directory beside `sessions`/`archived_sessions`.
pub fn codex_state_dbs(roots: &[String]) -> Vec<String> {
    let mut dirs: Vec<String> = Vec::new();
    for root in roots {
        let base = path::basename(root);
        if base == "sessions" || base == "archived_sessions" {
            let dir = path::dirname(root);
            if !dirs.iter().any(|existing| fold(existing.clone()) == fold(dir.clone())) {
                dirs.push(dir);
            }
        }
    }
    static STATE_SQLITE_RE: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"^state_([1-9]\d*)\.sqlite$").unwrap());
    let mut files = Vec::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut best: Option<(u64, String)> = None;
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().to_string();
            let Some(captures) = STATE_SQLITE_RE.captures(&name) else {
                continue;
            };
            let Ok(generation) = captures[1].parse::<u64>() else {
                continue;
            };
            let target = path::join(&[&dir, &name]);
            let Ok(stat) = fs::symlink_metadata(&target) else {
                continue;
            };
            if !stat.is_file() || stat.file_type().is_symlink() {
                continue;
            }
            if best.as_ref().is_none_or(|(prev, _)| generation > *prev) {
                best = Some((generation, target));
            }
        }
        if let Some((_, target)) = best {
            if !files.contains(&target) {
                files.push(target);
            }
        }
    }
    files
}

pub fn thread_names(roots: &[String], audit: &mut Audit) -> HashMap<String, String> {
    use std::sync::{Mutex, OnceLock};
    type ThreadNameCache = HashMap<String, (String, HashMap<String, String>)>;
    static CACHE: OnceLock<Mutex<ThreadNameCache>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));

    let mut names = HashMap::new();
    for target in thread_indexes(roots) {
        let stat = match fs::symlink_metadata(&target) {
            Ok(stat) => stat,
            Err(_) => continue,
        };
        if !stat.is_file() || stat.file_type().is_symlink() || stat.len() > 16 * 1024 * 1024 {
            continue;
        }
        let stamp = format!("{}:{}", stat.len(), mtime_ms(&stat));
        if let Ok(guard) = cache.lock() {
            if let Some((cached_stamp, cached_names)) = guard.get(&target) {
                if cached_stamp == &stamp {
                    names.extend(cached_names.iter().map(|(k, v)| (k.clone(), v.clone())));
                    continue;
                }
            }
        }
        let bytes = match read_bytes(&target, audit) {
            Ok(bytes) => bytes,
            Err(_) => continue,
        };
        let mut per_file = HashMap::new();
        for line in String::from_utf8_lossy(&bytes).split('\n') {
            if line.trim().is_empty() {
                continue;
            }
            let row: Value = match serde_json::from_str(line) {
                Ok(row) => row,
                Err(_) => continue,
            };
            if let (Some(Value::String(id)), Some(Value::String(name))) = (row.get("id"), row.get("thread_name")) {
                if !name.trim().is_empty() {
                    per_file.insert(id.clone(), name.clone());
                }
            }
        }
        names.extend(per_file.iter().map(|(k, v)| (k.clone(), v.clone())));
        if let Ok(mut guard) = cache.lock() {
            if guard.len() > 32 {
                guard.clear();
            }
            guard.insert(target, (stamp, per_file));
        }
    }
    names
}