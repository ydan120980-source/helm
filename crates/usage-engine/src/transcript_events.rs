use crate::{
    js_json, normalize,
    sessions::js_trim,
    time::{iso_from_ms, parse_iso},
    transcript_model::ReaderError,
    transcript_changes::{self, TranscriptChange},
    transcript_marks::{self, one_line, prefix, Citation},
};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::{
    borrow::Cow,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::LazyLock,
};
use url::Url;

pub const MAX_IMAGE: usize = 20 * 1024 * 1024;

macro_rules! pattern {
    ($expression:literal) => {{
        static REGEX: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new($expression).ok());
        REGEX.as_ref()
    }};
}

pub struct Text {
    pub kind: &'static str,
    pub value: String,
    pub marks: Map<String, Value>,
    pub merge: bool,
}

pub struct Call {
    pub id: Option<String>,
    pub once: bool,
    pub name: String,
    pub summary: String,
    pub change: Option<TranscriptChange>,
    pub commands: Option<Vec<String>>,
}

pub enum Event {
    Deduplicate(String),
    ClearUsage,
    Text(Text),
    Cite(Vec<Citation>),
    Compact {
        trigger: Option<String>,
        before: Option<i64>,
    },
    Usage {
        total: Option<i64>,
        key: Option<String>,
        signature: Option<String>,
    },
    Image {
        from: &'static str,
        mime: String,
        data: String,
        bytes: usize,
    },
    ImageFile {
        from: &'static str,
        mime: String,
        path: PathBuf,
        bytes: usize,
    },
    Call(Call),
    Output {
        id: Option<String>,
        text: Option<String>,
        failed: bool,
        untimed: bool,
    },
}

#[derive(Default)]
pub struct RowEvents {
    pub at: Option<String>,
    pub side: Option<String>,
    pub keep_side: bool,
    pub values: Vec<Event>,
}

pub fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}
pub fn array(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

pub(super) fn render(value: &Value) -> Cow<'_, str> {
    if value.is_null() {
        Cow::Borrowed("")
    } else if let Some(text) = value.as_str() {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(js_json::stringify(value))
    }
}

pub(super) fn line(text: &str, limit: usize) -> String {
    let line = one_line(text);
    if line.encode_utf16().count() > limit {
        format!("{}…", prefix(&line, limit))
    } else {
        line
    }
}

pub(super) fn time(value: &Value) -> Option<String> {
    let stamp = value.as_str().and_then(parse_iso).or_else(|| {
        value
            .as_f64()
            .filter(|value| value.abs() <= 8_640_000_000_000_000.0)
            .map(|value| value as i64)
    })?;
    Some(iso_from_ms(stamp))
}

fn integer(value: &Value) -> Option<i64> {
    value
        .as_f64()
        .filter(|value| value.abs() <= 9_007_199_254_740_991.0 && value.fract() == 0.0)
        .map(|value| value as i64)
}

fn tool_summary(input: &Value) -> String {
    let parsed = input
        .as_str()
        .and_then(|input| serde_json::from_str::<Value>(input).ok())
        .filter(|parsed| !parsed.is_null());
    let value = parsed.as_ref().unwrap_or(input);
    if value.is_object() || value.is_array() {
        let joined = value["command"]
            .as_array()
            .map(|args| args.iter().map(render).collect::<Vec<_>>().join(" "));
        let command = joined
            .as_deref()
            .or_else(|| value["command"].as_str())
            .or_else(|| {
                value["command"]
                    .is_null()
                    .then(|| value["cmd"].as_str())
                    .flatten()
            });
        if let Some(candidate) = command
            .into_iter()
            .chain(
                [
                    "file_path",
                    "filePath",
                    "path",
                    "absolute_path",
                    "pattern",
                    "query",
                    "url",
                    "description",
                    "prompt",
                ]
                .iter()
                .filter_map(|key| value[*key].as_str()),
            )
            .find(|value| !js_trim(value).is_empty())
        {
            return line(candidate, 240);
        }
    }
    line(&render(value), 240)
}

fn joined<'a>(
    content: &'a Value,
    separator: &str,
    extract: impl Fn(&'a Value) -> Option<&'a str>,
) -> String {
    array(content)
        .iter()
        .filter_map(extract)
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(separator)
}

pub(super) fn pieces(content: &Value, claude: bool) -> String {
    content.as_str().map(str::to_owned).unwrap_or_else(|| {
        joined(content, "\n", |part| {
            part.as_str().or_else(|| {
                (!claude || part["type"] == "text")
                    .then(|| part["text"].as_str())
                    .flatten()
            })
        })
    })
}

pub(super) fn mark(label: &str) -> Map<String, Value> {
    Map::from_iter([("label".to_owned(), json!(label))])
}

impl RowEvents {
    pub(super) fn text(&mut self, kind: &'static str, value: impl Into<String>) {
        self.marked(kind, value, Map::new(), false);
    }

    pub(super) fn marked(
        &mut self,
        kind: &'static str,
        value: impl Into<String>,
        marks: Map<String, Value>,
        merge: bool,
    ) {
        self.values.push(Event::Text(Text {
            kind,
            value: value.into(),
            marks,
            merge,
        }));
    }

    pub(super) fn user(&mut self, text: &str) {
        if transcript_marks::slash(text) {
            self.text("command", text);
            return;
        }
        let formatted = transcript_marks::classify(text);
        let kind = match formatted.kind.as_str() {
            "context" => "context",
            "command" => "command",
            _ => "user",
        };
        let mut marks = Map::new();
        if let Some(label) = formatted.label {
            marks.insert("label".to_owned(), json!(label));
        }
        if let Some(attached) = formatted.attached {
            marks.insert("attached".to_owned(), json!(attached));
        }
        if let Some(answered) = formatted.answered {
            marks.insert("answered".to_owned(), json!(answered));
        }
        self.marked(kind, formatted.text, marks, false);
    }

    fn reply(&mut self, text: &str) {
        let formatted = transcript_marks::citations(text);
        self.text("assistant", formatted.text);
        if let Some(cited) = formatted.cited.filter(|cited| !cited.is_empty()) {
            self.values.push(Event::Cite(cited));
        }
    }

    pub(super) fn unknown(&mut self, kind: &Value, value: &Value) {
        let name = if kind.is_null() {
            "未知".into()
        } else {
            render(kind)
        };
        self.marked(
            "context",
            js_json::pretty(value),
            mark(&format!("未识别的记录 · {}", line(&name, 40))),
            true,
        );
    }

    pub(super) fn compact(&mut self, trigger: &Value, before: &Value) {
        self.values.push(Event::Compact {
            trigger: trigger.as_str().map(|text| prefix(text, 40).to_owned()),
            before: integer(before),
        });
    }

    pub(super) fn usage(
        &mut self,
        agent: &str,
        raw: &Value,
        semantics: &str,
        key: Option<&str>,
        signature: Option<String>,
    ) {
        let report = normalize::normalize(
            agent,
            raw,
            &json!({"id": "turn", "session": "turn", "model": "unknown", "time": 1e12}),
            "turn",
            semantics,
        );
        let total = report
            .as_ref()
            .and_then(|report| integer(&report["totalTokens"]));
        if total.is_some() || signature.is_some() {
            self.values.push(Event::Usage {
                total,
                key: key.filter(|key| !key.is_empty()).map(str::to_owned),
                signature,
            });
        }
    }

    pub(super) fn image(&mut self, from: &str, mime: &str, data: &str) {
        let Some(mime) = canonical_image_mime(mime) else {
            return;
        };
        let data: String = data
            .chars()
            .filter(|character| !character.is_whitespace() && *character != '\u{feff}')
            .collect();
        let without_padding = data.strip_suffix('=').unwrap_or(&data);
        let without_padding = if data.ends_with('=') {
            without_padding.strip_suffix('=').unwrap_or(without_padding)
        } else {
            without_padding
        };
        let bytes = without_padding.len().saturating_mul(3) / 4;
        if bytes == 0 {
            return;
        }
        let from = if from == "assistant" {
            "assistant"
        } else {
            "user"
        };
        if bytes > MAX_IMAGE {
            self.text(from, "[图片过大，未显示]");
            return;
        }
        self.values.push(Event::Image {
            from,
            mime: mime.to_owned(),
            data,
            bytes,
        });
    }

    pub(super) fn image_file(
        &mut self,
        from: &str,
        allowed_roots: &[PathBuf],
        raw_path_or_uri: &str,
        declared_mime: Option<&str>,
    ) -> bool {
        let speaker = if from == "assistant" {
            "assistant"
        } else {
            "user"
        };
        match resolve_local_image(allowed_roots, raw_path_or_uri, declared_mime) {
            LocalImageResolution::Valid { path, mime, bytes } => {
                self.values.push(Event::ImageFile {
                    from: speaker,
                    mime,
                    path,
                    bytes,
                });
                true
            }
            LocalImageResolution::TooLarge => {
                self.marked("context", "[图片过大，未显示]", mark("附件"), false);
                true
            }
            LocalImageResolution::Invalid => false,
        }
    }

    pub(super) fn url_image(&mut self, from: &str, url: &Value) -> bool {
        let matched = pattern!(r"^data:(image/[a-z+]+);base64,([A-Za-z0-9+/=\s]+)$")
            .and_then(|pattern| pattern.captures(string(url)));
        if let Some(captures) = matched {
            self.image(from, &captures[1], &captures[2]);
            true
        } else {
            false
        }
    }

    pub(super) fn call_once(&mut self, id: &Value, name: &str, input: &Value) {
        self.call(id, name, input);
        if let Some(Event::Call(call)) = self.values.last_mut() {
            call.once = true;
        }
    }

    pub(super) fn call(&mut self, id: &Value, name: &str, input: &Value) {
        let change = transcript_changes::change(name, input);
        self.tool(id, name, input, None, change, None);
    }

    pub(super) fn tool(
        &mut self,
        id: &Value,
        name: &str,
        input: &Value,
        summary: Option<String>,
        change: Option<TranscriptChange>,
        commands: Option<Vec<String>>,
    ) {
        let name = if name.is_empty() { "tool" } else { name };
        let summary = summary.unwrap_or_else(|| {
            change
                .as_ref()
                .map(|change| {
                    line(
                        &change
                            .files
                            .iter()
                            .map(|file| file.path.as_str())
                            .collect::<Vec<_>>()
                            .join("、"),
                        240,
                    )
                })
                .unwrap_or_else(|| tool_summary(input))
        });
        self.values.push(Event::Call(Call {
            once: false,
            id: id.as_str().map(str::to_owned),
            name: line(name, 80),
            summary,
            change,
            commands,
        }));
    }

    pub(super) fn result(&mut self, id: &Value, output: &Value, failed: bool) {
        self.result_at(id, output, failed, false);
    }

    pub(super) fn result_untimed(&mut self, id: &Value, output: &Value, failed: bool) {
        self.result_at(id, output, failed, true);
    }

    fn result_at(&mut self, id: &Value, output: &Value, failed: bool, untimed: bool) {
        self.values.push(Event::Output {
            untimed,
            id: id.as_str().map(str::to_owned),
            text: (!output.is_null()).then(|| render(output).into_owned()),
            failed,
        });
    }

    fn codex_output(&mut self, raw: &Value) -> Value {
        if let Some(list) = raw.as_array().or_else(|| raw["content_items"].as_array()) {
            let mut words = Vec::new();
            for part in list {
                if let Some(text) = part["text"].as_str() {
                    words.push(text.to_owned());
                } else if part["type"] == "input_image" {
                    if !self.url_image("assistant", &part["image_url"]) {
                        words.push("[图片]".to_owned());
                    }
                } else if part["type"] != "encrypted_content" {
                    words.push(js_json::stringify(part));
                }
            }
            json!(words.join("\n"))
        } else {
            raw.to_owned()
        }
    }
}

pub fn codex_message(row: &Value) -> bool {
    (if row["type"] == "response_item" {
        &row["payload"]
    } else {
        row
    })["type"]
        == "message"
}

const CODEX_ITEMS: &[&str] = &[
    "message",
    "agent_message",
    "reasoning",
    "local_shell_call",
    "function_call",
    "custom_tool_call",
    "tool_search_call",
    "function_call_output",
    "custom_tool_call_output",
    "local_shell_call_output",
    "tool_search_output",
    "web_search_call",
    "image_generation_call",
    "compaction",
    "context_compaction",
    "compaction_summary",
];
const CODEX_QUIET: &[&str] = &[
    "ghost_snapshot",
    "additional_tools",
    "configuration_update",
    "compaction_trigger",
    "other",
    "token_usage_record",
    "world_state",
    "retained_context",
];

pub fn codex(row: &Value, events: bool) -> RowEvents {
    let mut out = RowEvents {
        at: time(&row["timestamp"]),
        ..RowEvents::default()
    };
    let kind = string(&row["type"]);
    let payload = &row["payload"];
    if kind == "compacted" {
        out.compact(&Value::Null, &Value::Null);
        if let Some(text) = payload["message"].as_str() {
            out.marked("context", text, mark("压缩摘要"), false);
        }
    } else if kind == "event_msg" {
        match string(&payload["type"]) {
            "token_count" if !payload["info"].is_null() => {
                let info = &payload["info"];
                let signature = js_json::stringify(&json!([
                    info["total_token_usage"],
                    info["last_token_usage"]
                ]));
                out.usage(
                    "codex",
                    &info["last_token_usage"],
                    "inclusive",
                    None,
                    Some(signature),
                );
            }
            "context_compacted" => out.compact(&Value::Null, &Value::Null),
            "turn_aborted" => {
                let reason = payload["reason"]
                    .as_str()
                    .map(|reason| format!("：{reason}"))
                    .unwrap_or_default();
                out.marked(
                    "context",
                    format!("这一轮被中断{reason}"),
                    mark("这一轮被中断"),
                    false,
                );
            }
            "entered_review_mode" => {
                out.marked("context", js_json::pretty(payload), mark("进入审查"), false)
            }
            "exited_review_mode" => {
                out.marked("context", js_json::pretty(payload), mark("结束审查"), false)
            }
            "item_completed" if string(&payload["item"]["type"]).eq_ignore_ascii_case("plan") => {
                if let Some(text) = payload["item"]["text"].as_str() {
                    out.marked("context", text, mark("计划"), false);
                }
            }
            "user_message" if events => out.user(string(&payload["message"])),
            "agent_message" if events => out.reply(string(&payload["message"])),
            "agent_reasoning" if events => out.text("thinking", render(&payload["text"])),
            _ => {}
        }
    } else if kind == "response_item" || CODEX_ITEMS.contains(&kind) {
        if kind != "response_item" || payload.is_object() || payload.is_array() {
            codex_item(
                &mut out,
                if kind == "response_item" {
                    payload
                } else {
                    row
                },
            );
        }
    } else if row["type"].is_string()
        && !matches!(
            kind,
            "session_meta"
                | "turn_context"
                | "token_usage_record"
                | "world_state"
                | "retained_context"
        )
    {
        out.unknown(&row["type"], row);
    }
    out
}

fn codex_item(out: &mut RowEvents, payload: &Value) {
    let kind = string(&payload["type"]);
    let id = &payload["call_id"];
    match kind {
        "message" => {
            let role = string(&payload["role"]);
            let text = joined(&payload["content"], "\n\n", |part| part["text"].as_str());
            match role {
                "user" => out.user(&text),
                "assistant" => out.reply(&text),
                _ => out.text("context", text),
            }
            for part in array(&payload["content"])
                .iter()
                .filter(|part| part["type"] == "input_image")
            {
                if !out.url_image(role, &part["image_url"]) && role == "user" {
                    out.text("user", "[图片]");
                }
            }
        }
        "agent_message" => {
            let author = payload["author"]
                .as_str()
                .map(|author| format!(" · {}", line(author, 40)))
                .unwrap_or_default();
            out.marked(
                "context",
                pieces(&payload["content"], false),
                mark(&format!("子 Agent 消息{author}")),
                false,
            );
        }
        "reasoning" => out.text(
            "thinking",
            array(&payload["summary"])
                .iter()
                .chain(array(&payload["content"]))
                .filter_map(|part| part["text"].as_str())
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n"),
        ),
        "compaction" | "context_compaction" | "compaction_summary" => {
            out.compact(&Value::Null, &Value::Null)
        }
        "tool_search_call" => out.call(id, "tool_search", &payload["arguments"]),
        "tool_search_output" => out.result(
            id,
            &json!(if payload["tools"].is_null() {
                "[]".to_owned()
            } else {
                js_json::pretty(&payload["tools"])
            }),
            payload["status"] == "failed",
        ),
        "image_generation_call" => {
            let input = if let Some(prompt) = payload.get("revised_prompt") {
                json!({"prompt": prompt})
            } else {
                json!({})
            };
            out.call(&payload["id"], "image_generation", &input);
            out.image("assistant", "image/png", string(&payload["result"]));
        }
        "function_call" | "custom_tool_call" => {
            let name = string(&payload["name"]);
            if kind == "custom_tool_call" && name == "exec" {
                let source = string(&payload["input"]);
                if let Some(code) = transcript_marks::code_mode(source) {
                    let change = code
                        .patch
                        .as_deref()
                        .and_then(transcript_changes::from_patch);
                    out.tool(
                        id,
                        &code.name,
                        &Value::Null,
                        Some(code.summary).filter(|text| !text.is_empty()),
                        change,
                        Some(code.commands),
                    );
                } else {
                    let code = source
                        .split_once('\n')
                        .filter(|(first, _)| first.starts_with("// @exec:"))
                        .map_or(source, |(_, tail)| tail);
                    out.tool(
                        id,
                        "exec",
                        &json!(code),
                        None,
                        transcript_changes::from_patch(code),
                        Some(Vec::new()),
                    );
                }
            } else {
                let name = payload["namespace"]
                    .as_str()
                    .filter(|name| !name.is_empty())
                    .map(|namespace| format!("{namespace}__{name}"));
                let input = payload
                    .get("arguments")
                    .filter(|value| !value.is_null())
                    .unwrap_or(&payload["input"]);
                out.call(
                    id,
                    name.as_deref().unwrap_or(string(&payload["name"])),
                    input,
                );
            }
        }
        "local_shell_call" => {
            let input = if let Some(command) = payload["action"].get("command") {
                json!({"command": command})
            } else {
                json!({})
            };
            out.call(id, "shell", &input);
        }
        "web_search_call" => {
            let action = &payload["action"];
            let queries = action["queries"]
                .as_array()
                .map(|queries| queries.iter().map(render).collect::<Vec<_>>().join("、"));
            let query = action["query"]
                .as_str()
                .or(queries.as_deref())
                .or(action["pattern"].as_str())
                .or(action["url"].as_str())
                .unwrap_or_default();
            out.call(&payload["id"], "web_search", &json!({"query": query}));
        }
        "function_call_output" | "custom_tool_call_output" | "local_shell_call_output" => {
            let output = &payload["output"];
            let raw = if output.is_string() {
                output.to_owned()
            } else {
                out.codex_output(
                    output
                        .get("content")
                        .filter(|value| !value.is_null())
                        .unwrap_or(output),
                )
            };
            let parsed = raw
                .as_str()
                .filter(|raw| {
                    raw.trim_start_matches([' ', '\t', '\r', '\n'])
                        .starts_with('{')
                })
                .and_then(|value| serde_json::from_str::<Value>(value).ok());
            let exit = parsed
                .as_ref()
                .and_then(|parsed| integer(&parsed["metadata"]["exit_code"]))
                .or_else(|| integer(&output["metadata"]["exit_code"]));
            let said = pattern!(r"(?m)^Process exited with code ([0-9]+)\r?$")
                .and_then(|pattern| pattern.captures(prefix(string(&raw), 400)))
                .is_some_and(|matched| &matched[1] != "0");
            let failed = exit.is_some_and(|exit| exit != 0) || output["success"] == false || said;
            let reported = parsed
                .as_ref()
                .and_then(|value| value.get("output"))
                .filter(|value| value.is_string())
                .unwrap_or(&raw);
            out.result(id, reported, failed);
        }
        other if CODEX_QUIET.contains(&other) => {}
        _ => out.unknown(&payload["type"], payload),
    }
}

const CLAUDE_QUIET: &[&str] = &[
    "summary",
    "file-history-snapshot",
    "queue-operation",
    "progress",
    "custom-title",
    "ai-title",
    "last-prompt",
    "pr-link",
    "permission-mode",
    "agent-name",
    "agent-color",
    "agent-setting",
    "tag",
    "mode",
    "worktree-state",
    "content-replacement",
    "marble-origami-commit",
    "marble-origami-snapshot",
    "attribution-snapshot",
    "speculation-accept",
    "task-summary",
    "atis-latch",
    "bridge-session",
    "file-history-delta",
    "cost-state",
    "artifact-comment-monitor",
    "artifact-autoreact-ledger",
    "frame-link",
];
const QODER_EXTRA_QUIET: &[&str] = &[
    "workspace-directories",
    "runtime-config",
    "token-stats",
    "model.response.completed",
];
const CLAUDE_NOISE: &[&str] = &[
    "skill_listing",
    "deferred_tools_delta",
    "mcp_instructions_delta",
    "todo_reminder",
    "task_reminder",
    "hook_success",
    "hook_additional_context_empty",
    "token_usage",
    "budget_usd",
    "output_token_usage",
];

fn command(text: &str) -> String {
    pattern!(r"</?[a-z-]+>").map_or_else(
        || one_line(text),
        |pattern| one_line(&pattern.replace_all(text, " ")),
    )
}

pub fn claude(row: &Value, side: Option<&str>, embedded: bool) -> RowEvents {
    claude_like(row, side, embedded, "claude", false)
}

pub fn qoder(row: &Value, side: Option<&str>, embedded: bool) -> RowEvents {
    claude_like(row, side, embedded, "qoder", true)
}

fn claude_like(
    row: &Value,
    side: Option<&str>,
    embedded: bool,
    owner: &str,
    qoder_quiet: bool,
) -> RowEvents {
    if row["type"] == "progress"
        && embedded
        && row["data"]["type"] == "agent_progress"
        && row["data"]["message"]["message"].is_object()
    {
        let mut out = claude_like(
            &row["data"]["message"],
            side.or(row["data"]["agentId"].as_str().filter(|id| !id.is_empty()))
                .or(Some("agent")),
            false,
            owner,
            qoder_quiet,
        );
        if row["data"]["message"]["timestamp"].is_null() {
            out.at = time(&row["timestamp"]);
        }
        return out;
    }
    let internal = row["isSidechain"] == true;
    let origin = side.or_else(|| {
        internal.then(|| {
            row["agentId"]
                .as_str()
                .filter(|id| !id.is_empty())
                .unwrap_or("agent")
        })
    });
    let mut out = RowEvents {
        at: time(&row["timestamp"]),
        side: origin.map(str::to_owned),
        ..RowEvents::default()
    };
    match string(&row["type"]) {
        "system" => {
            let kind = string(&row["subtype"]);
            match kind {
                "compact_boundary" => {
                    out.side = side.map(str::to_owned);
                    out.compact(
                        &row["compactMetadata"]["trigger"],
                        &row["compactMetadata"]["preTokens"],
                    );
                }
                "microcompact_boundary" => {}
                other => {
                    let text = row["content"].as_str().map(str::to_owned).or_else(|| {
                        (!row["error"].is_null()).then(|| js_json::pretty(&row["error"]))
                    });
                    if let Some(text) = text {
                        if other == "local_command" {
                            out.text("command", command(&text));
                        } else {
                            let label = match other {
                                "api_error" => "接口错误",
                                "informational" => "提示",
                                "stop_hook_summary" => "Hook",
                                "away_summary" => "离开时的摘要",
                                "scheduled_task_fire" => "定时任务",
                                _ => "系统消息",
                            };
                            out.marked("context", text, mark(label), false);
                        }
                    }
                }
            }
        }
        "attachment" => {
            let note = &row["attachment"];
            if note["type"] == "queued_command" {
                let value = note
                    .get("prompt")
                    .filter(|value| !value.is_null())
                    .unwrap_or(&note["content"]);
                out.user(&pieces(value, true));
            } else if !note.is_null() && !CLAUDE_NOISE.contains(&string(&note["type"])) {
                let body = note["content"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| js_json::pretty(note));
                out.marked("context", body, mark("附加内容"), true);
            }
        }
        "user" if !row["message"].is_null() => claude_message(&mut out, row, "user", owner),
        "assistant" if !row["message"].is_null() => claude_message(&mut out, row, "assistant", owner),
        other
            if row["type"].is_string()
                && !CLAUDE_QUIET.contains(&other)
                && !(qoder_quiet && QODER_EXTRA_QUIET.contains(&other))
                && !matches!(other, "user" | "assistant") =>
        {
            out.keep_side = true;
            out.unknown(&row["type"], row);
        }
        _ => out.keep_side = true,
    }
    out
}

fn claude_message(out: &mut RowEvents, row: &Value, speaker: &'static str, owner: &str) {
    let message = &row["message"];
    let content = &message["content"];
    if row["isCompactSummary"] == true {
        out.marked("context", pieces(content, true), mark("压缩摘要"), false);
        return;
    }
    if row["isMeta"] == true {
        out.text("context", pieces(content, true));
        return;
    }
    if let Some(text) = content.as_str() {
        if speaker == "assistant" {
            out.text("assistant", text);
        } else if ["<command-name", "<command-message", "<local-command-stdout"]
            .iter()
            .any(|tag| js_trim(text).starts_with(tag))
        {
            out.text("command", command(text));
        } else {
            out.user(text);
        }
    } else {
        for part in array(content).iter().filter(|part| part.is_object()) {
            let source = &part["source"];
            match string(&part["type"]) {
                "text" if speaker == "user" => out.user(string(&part["text"])),
                "text" => out.text("assistant", render(&part["text"])),
                "thinking" => out.text("thinking", render(&part["thinking"])),
                "tool_use" | "server_tool_use" | "mcp_tool_use" => {
                    out.call(&part["id"], string(&part["name"]), &part["input"])
                }
                kind if kind == "tool_result" || kind.ends_with("_tool_result") => {
                    let result = &part["content"];
                    let mut text = pieces(result, true);
                    if text.is_empty()
                        && (array(result).iter().any(|piece| piece["type"] != "image")
                            || (!result.is_array() && !result.is_null()))
                    {
                        text = js_json::pretty(result);
                    }
                    out.result(&part["tool_use_id"], &json!(text), part["is_error"] == true);
                    for piece in array(result).iter().filter(|piece| {
                        piece["type"] == "image" && piece["source"]["type"] == "base64"
                    }) {
                        out.image(
                            "assistant",
                            string(&piece["source"]["media_type"]),
                            string(&piece["source"]["data"]),
                        );
                    }
                }
                "image" if source["type"] == "base64" => out.image(
                    speaker,
                    string(&source["media_type"]),
                    string(&source["data"]),
                ),
                "image" => out.text(speaker, "[图片]"),
                "document" => out.text(
                    speaker,
                    format!(
                        "[文档] {}",
                        line(
                            part["title"]
                                .as_str()
                                .filter(|text| !text.is_empty())
                                .unwrap_or(string(&source["media_type"])),
                            120
                        )
                    ),
                ),
                "redacted_thinking" | "tool_reference" => {}
                _ => out.unknown(&part["type"], part),
            }
        }
    }
    if speaker == "assistant" && !message["usage"].is_null() {
        let key = message["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .or(row["uuid"].as_str());
        out.usage(owner, &message["usage"], "exclusive", key, None);
    }
}

pub(crate) enum LocalImageResolution {
    Valid {
        path: PathBuf,
        mime: String,
        bytes: usize,
    },
    TooLarge,
    Invalid,
}

pub(crate) fn canonical_image_mime(raw: &str) -> Option<&'static str> {
    let base = raw.split(';').next().unwrap_or(raw).trim();
    if base.eq_ignore_ascii_case("image/png") {
        Some("image/png")
    } else if base.eq_ignore_ascii_case("image/jpeg") || base.eq_ignore_ascii_case("image/jpg") {
        Some("image/jpeg")
    } else if base.eq_ignore_ascii_case("image/gif") {
        Some("image/gif")
    } else if base.eq_ignore_ascii_case("image/webp") {
        Some("image/webp")
    } else {
        None
    }
}

fn mime_from_extension(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?;
    if ext.eq_ignore_ascii_case("png") {
        Some("image/png")
    } else if ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg") {
        Some("image/jpeg")
    } else if ext.eq_ignore_ascii_case("gif") {
        Some("image/gif")
    } else if ext.eq_ignore_ascii_case("webp") {
        Some("image/webp")
    } else {
        None
    }
}

fn sniff_image_mime(path: &Path) -> Option<&'static str> {
    let mut file = fs::File::open(path).ok()?;
    let mut buf = [0u8; 12];
    let mut read = 0usize;
    while read < buf.len() {
        let n = file.read(&mut buf[read..]).ok()?;
        if n == 0 {
            break;
        }
        read += n;
    }
    let head = &buf[..read];
    if head.len() >= 8 && &head[..8] == b"\x89PNG\r\n\x1a\n" {
        Some("image/png")
    } else if head.len() >= 3 && head[0] == 0xFF && head[1] == 0xD8 && head[2] == 0xFF {
        Some("image/jpeg")
    } else if head.len() >= 6 && (&head[..6] == b"GIF87a" || &head[..6] == b"GIF89a") {
        Some("image/gif")
    } else if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

fn is_symlink_or_reparse(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_type().is_symlink() || (meta.file_attributes() & 0x0400) != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

fn local_path_from_raw(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    let head = trimmed.as_bytes();
    let starts_ascii = |prefix: &[u8]| {
        head.len() >= prefix.len() && head[..prefix.len()].eq_ignore_ascii_case(prefix)
    };
    if starts_ascii(b"http://") || starts_ascii(b"https://") || starts_ascii(b"data:") {
        return None;
    }
    let path = if starts_ascii(b"file://") {
        let parsed = Url::parse(trimmed).ok()?;
        if parsed.scheme() != "file" {
            return None;
        }
        parsed.to_file_path().ok()?
    } else {
        PathBuf::from(trimmed)
    };
    path.is_absolute().then_some(path)
}

fn is_strict_child(canon_child: &Path, canon_root: &Path) -> bool {
    if canon_child == canon_root || !canon_child.starts_with(canon_root) {
        return false;
    }
    #[cfg(windows)]
    {
        let child = canon_child.to_string_lossy().to_lowercase();
        let mut root = canon_root.to_string_lossy().to_lowercase();
        if !root.ends_with('\\') && !root.ends_with('/') {
            root.push('\\');
        }
        child.starts_with(&root)
    }
    #[cfg(not(windows))]
    {
        true
    }
}

fn contained_canonical_file(allowed_roots: &[PathBuf], raw: &str) -> Option<(PathBuf, u64)> {
    let candidate = local_path_from_raw(raw)?;
    let meta = fs::symlink_metadata(&candidate).ok()?;
    if is_symlink_or_reparse(&meta) || !meta.file_type().is_file() {
        return None;
    }
    let canon_file = fs::canonicalize(&candidate).ok()?;
    let mut matched_root: Option<PathBuf> = None;
    for root in allowed_roots {
        let Ok(root_meta) = fs::symlink_metadata(root) else {
            continue;
        };
        if is_symlink_or_reparse(&root_meta) || !root_meta.file_type().is_dir() {
            continue;
        }
        let Ok(canon_root) = fs::canonicalize(root) else {
            continue;
        };
        if is_strict_child(&canon_file, &canon_root) {
            matched_root = Some(canon_root);
            break;
        }
    }
    let canon_root = matched_root?;
    let mut cursor = candidate.parent();
    while let Some(dir) = cursor {
        let dir_meta = fs::symlink_metadata(dir).ok()?;
        if is_symlink_or_reparse(&dir_meta) || !dir_meta.is_dir() {
            return None;
        }
        let canon_dir = fs::canonicalize(dir).ok()?;
        if canon_dir == canon_root {
            return Some((canon_file, meta.len()));
        }
        if !is_strict_child(&canon_dir, &canon_root) {
            return None;
        }
        cursor = dir.parent();
    }
    None
}

pub(crate) fn resolve_local_image(
    allowed_roots: &[PathBuf],
    raw_path_or_uri: &str,
    declared_mime: Option<&str>,
) -> LocalImageResolution {
    if allowed_roots.is_empty() {
        return LocalImageResolution::Invalid;
    }
    let Some((canon_file, len)) = contained_canonical_file(allowed_roots, raw_path_or_uri) else {
        return LocalImageResolution::Invalid;
    };
    if len == 0 {
        return LocalImageResolution::Invalid;
    }
    let declared = declared_mime.unwrap_or("").trim();
    let sniffed = sniff_image_mime(&canon_file);
    let mime = if let Some(found) = sniffed {
        found
    } else if let Some(valid_declared) = canonical_image_mime(declared) {
        valid_declared
    } else if declared.is_empty() || declared.eq_ignore_ascii_case("application/octet-stream") {
        let Some(ext_mime) = mime_from_extension(&canon_file) else {
            return LocalImageResolution::Invalid;
        };
        ext_mime
    } else {
        return LocalImageResolution::Invalid;
    };
    if len > MAX_IMAGE as u64 {
        return LocalImageResolution::TooLarge;
    }
    LocalImageResolution::Valid {
        path: canon_file,
        mime: mime.to_owned(),
        bytes: len as usize,
    }
}

pub(crate) fn safe_local_attachment_label(
    allowed_roots: &[PathBuf],
    raw_path_or_uri: Option<&str>,
) -> String {
    let Some(raw) = raw_path_or_uri else {
        return "[附件]".to_owned();
    };
    let Some((canon_file, _)) = contained_canonical_file(allowed_roots, raw) else {
        return "[附件]".to_owned();
    };
    canon_file
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .map(|name| line(name, 120))
        .unwrap_or_else(|| "[附件]".to_owned())
}

pub(crate) fn antigravity_image_roots(source_path: &Path) -> Vec<PathBuf> {
    if let Some(conv_dir) = source_path.ancestors().nth(3) {
        if conv_dir
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            == Some("brain")
        {
            return vec![conv_dir.to_owned()];
        }
    }
    source_path
        .parent()
        .map(|parent| vec![parent.to_owned()])
        .unwrap_or_default()
}

pub(crate) fn workbuddy_image_roots(source_path: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for ancestor in source_path.parent().into_iter().flat_map(|p| p.ancestors()).take(5) {
        if ancestor.parent().is_none() {
            break;
        }
        for sub in ["blobs", "clipboard-images"] {
            let dir = ancestor.join(sub);
            if fs::symlink_metadata(&dir).is_ok_and(|meta| !is_symlink_or_reparse(&meta) && meta.is_dir()) {
                roots.push(dir);
            }
        }
        if !roots.is_empty() {
            break;
        }
    }
    roots
}

pub(crate) fn cursor_image_roots(source_path: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(parent) = source_path.parent() {
        roots.push(parent.to_owned());
        if parent.file_name().and_then(|n| n.to_str()) == Some("subagents") {
            if let Some(grand) = parent.parent() {
                roots.push(grand.to_owned());
            }
        }
    }
    roots
}

pub(crate) fn deepseek_object_path(source_path: &Path, attachment_id: &str) -> Option<(PathBuf, PathBuf)> {
    let trimmed = attachment_id.trim();
    let hex = trimmed.strip_prefix("sha256:").unwrap_or(trimmed);
    if hex.len() != 64 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    for ancestor in source_path.parent().into_iter().flat_map(|p| p.ancestors()).take(5) {
        if ancestor.file_name().and_then(|name| name.to_str()) == Some("sessions") {
            let dsh_root = ancestor.parent()?;
            let objects_root = dsh_root.join("attachments").join("v1").join("objects");
            let candidate = objects_root.join(&hex[..2]).join(hex);
            return Some((objects_root, candidate));
        }
    }
    None
}

pub(crate) fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        let triple = ((b0 as u32) << 16) | ((b1 as u32) << 8) | (b2 as u32);
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub(crate) fn read_image_file_base64(path: &Path) -> Result<String, ReaderError> {
    let meta = fs::symlink_metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            ReaderError::NotFound
        } else {
            ReaderError::Unreadable
        }
    })?;
    if is_symlink_or_reparse(&meta) || !meta.file_type().is_file() {
        return Err(ReaderError::InvalidPart);
    }
    let len = meta.len();
    if len == 0 || len > MAX_IMAGE as u64 {
        return Err(ReaderError::TooLarge);
    }
    let bytes = fs::read(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            ReaderError::NotFound
        } else {
            ReaderError::Unreadable
        }
    })?;
    if bytes.is_empty() || bytes.len() > MAX_IMAGE {
        return Err(ReaderError::TooLarge);
    }
    Ok(encode_base64(&bytes))
}
