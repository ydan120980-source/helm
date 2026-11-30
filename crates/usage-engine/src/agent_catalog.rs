use crate::js_json::stringify;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

const DEFINITIONS: [(&str, &str, &str, &str); 18] = [
    ("codex", "Codex", "Codex Desktop / CLI", "会话日志 · Desktop / CLI"),
    ("claude", "Claude Code", "Claude Code", "项目会话 · assistant 用量"),
    ("opencode", "OpenCode", "OpenCode", "SQLite 或历史 message JSON"),
    ("workbuddy", "WorkBuddy", "WorkBuddy", "会话明细优先 · 数据库总量作为补充"),
    ("mimo", "MiMo Code", "MiMo Code / Desktop", "SQLite · CLI / Desktop"),
    ("gemini", "Gemini CLI", "Gemini CLI", "本地 chats · JSON / JSONL"),
    ("cursor", "Cursor", "Cursor IDE / SDK / 用量导出", "自动发现 IDE 对话记录与 SDK index.db；也可导入 runs.ndjson 或逐请求 CSV 统计用量"),
    ("zcode", "ZCode", "ZCode", "本地 model_usage · 每次模型调用"),
    ("deepseek", "DeepSeek Harness", "DeepSeek Harness", "本地会话 · JSONL / Zstandard · v2–v4"),
    ("antigravity", "Antigravity", "Antigravity", "对话记录 · 用量来自 transcript，模型来自对话库"),
    ("copilot", "GitHub Copilot", "GitHub Copilot CLI", "本地 session-state · 可选 OTel 调用记录"),
    ("cline", "Cline", "Cline IDE / CLI", "任务调用用量 · IDE / CLI"),
    ("pi", "Pi", "Pi coding agent", "v3 会话 JSONL · assistant 用量"),
    ("continue", "Continue", "Continue", "本地 devdata.sqlite · 客户端估算用量"),
    ("kilo", "Kilo Code", "Kilo Code IDE / CLI", "任务用量 · IDE / CLI 数据库"),
    ("qwen", "Qwen Code", "Qwen Code", "本地 chats JSONL · usageMetadata"),
    ("kimi", "Kimi", "Kimi CLI / Code", "本地 wire JSONL · 逐调用用量"),
    ("qoder", "Qoder", "Qoder IDE / CLI", "项目会话 JSONL · IDE 本地数据库"),
];

const USAGE_ONLY: [&str; 7] = ["copilot", "cline", "pi", "continue", "kilo", "qwen", "kimi"];

pub fn is_builtin(id: &str) -> bool {
    DEFINITIONS.iter().any(|(agent, ..)| *agent == id)
}

pub fn builtin_icon(id: &str) -> Option<String> {
    if is_builtin(id) {
        Some(format!("agents/{id}"))
    } else {
        None
    }
}

pub fn custom_id(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("custom-") else { return false };
    rest.len() == 36 && rest.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

pub fn builtin_agents() -> Value {
    let mut agents = Map::new();
    for (id, name, label, hint) in DEFINITIONS {
        let mut meta = Map::new();
        meta.insert("name".into(), json!(name));
        meta.insert("label".into(), json!(label));
        meta.insert("hint".into(), json!(hint));
        meta.insert("icon".into(), json!(format!("agents/{id}")));
        meta.insert("quota".into(), json!(id == "codex"));
        if USAGE_ONLY.contains(&id) {
            meta.insert("usageOnly".into(), json!(true));
        }
        agents.insert(id.into(), Value::Object(meta));
    }
    Value::Object(agents)
}

pub fn revision(agents: &Value) -> String {
    let mut hasher = Sha256::new();
    hasher.update(stringify(agents).as_bytes());
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn catalog(state: &Value) -> Value {
    let mut agents = builtin_agents();
    let Some(map) = agents.as_object_mut() else {
        return agents;
    };
    if let Some(custom) = state.get("customSources").and_then(|v| v.as_object()) {
        for (id, source) in custom {
            if !custom_id(id) {
                continue;
            }
            let name = source.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let archived = source.get("archived") == Some(&json!(true));
            let mut meta = Map::new();
            meta.insert("name".into(), json!(name));
            meta.insert("label".into(), json!(name));
            meta.insert(
                "hint".into(),
                json!(if archived {
                    "已移除 · 历史统计保留"
                } else {
                    "自定义 JSONL · 逐请求用量"
                }),
            );
            meta.insert("icon".into(), json!("ui/layout-grid"));
            meta.insert("quota".into(), json!(false));
            meta.insert("custom".into(), json!(true));
            meta.insert("archived".into(), json!(archived));
            map.insert(id.clone(), Value::Object(meta));
        }
    }
    agents
}