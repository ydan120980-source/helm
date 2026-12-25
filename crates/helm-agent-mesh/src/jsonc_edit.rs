//! Safe JSONC (JSON with comments & trailing commas) reader and comment-preserving surgical patcher.
//!
//! Used by Helm's MCP & Hook installers so editing `.jsonc` files like `opencode.jsonc`
//! and `mimocode.jsonc` preserves user comments, formatting, and sibling entries verbatim,
//! and fails closed if a patched document fails round-trip verification.

use serde_json::{json, Map, Value};

/// Strip `//` line comments, `/* ... */` block comments, and trailing commas outside string literals.
pub fn strip_jsonc(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;

    while i < len {
        let b = bytes[i];
        if in_string {
            let ch = raw[i..].chars().next().unwrap();
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += ch.len_utf8();
            continue;
        }
        if b == b'"' {
            in_string = true;
            out.push('"');
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            if i + 1 < len {
                i += 2;
            } else {
                i = len;
            }
            continue;
        }
        let ch = raw[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    strip_trailing_commas(&out)
}

fn strip_trailing_commas(input: &str) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;

    while i < len {
        let ch = input[i..].chars().next().unwrap();
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            i += ch.len_utf8();
            continue;
        }
        if ch == '"' {
            in_string = true;
            out.push(ch);
            i += 1;
            continue;
        }
        if ch == ',' {
            let mut j = i + 1;
            while j < len && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < len && (bytes[j] == b'}' || bytes[j] == b']') {
                i += 1;
                continue;
            }
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Detect whether raw JSON/JSONC text contains comments outside strings.
pub fn has_jsonc_comments(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;
    while i < len {
        let b = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_string = true;
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < len && (bytes[i + 1] == b'/' || bytes[i + 1] == b'*') {
            return true;
        }
        i += 1;
    }
    false
}

/// Parse a JSON or JSONC document into a `serde_json::Value` object.
/// Empty or whitespace-only input returns an empty JSON object `{}`.
pub fn parse_jsonc_object(raw: &str) -> Result<Value, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(json!({}));
    }
    let cleaned = strip_jsonc(raw);
    let val: Value =
        serde_json::from_str(&cleaned).map_err(|_| "MCP_CONFIG_INVALID_JSON".to_owned())?;
    if !val.is_object() {
        return Err("MCP_CONFIG_INVALID_JSON".to_owned());
    }
    Ok(val)
}

/// Navigate a nested object path like `["mcp", "servers"]` and read a member value.
pub fn get_nested_value<'a>(root: &'a Value, path: &[&str], entry_key: &str) -> Option<&'a Value> {
    let mut cur = root;
    for seg in path {
        cur = cur.get(*seg)?;
    }
    cur.get(entry_key)
}

#[derive(Debug, Clone)]
struct MemberSpan {
    key: String,
    key_start: usize,
    value_start: usize,
    value_end: usize,
    trailing_comma: Option<usize>,
    value_obj: Option<ObjectSpan>,
}

#[derive(Debug, Clone)]
struct ObjectSpan {
    open_brace: usize,
    close_brace: usize,
    members: Vec<MemberSpan>,
}

struct SpanParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> SpanParser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws_and_comments(&mut self) -> Result<(), String> {
        let len = self.bytes.len();
        loop {
            while self.pos < len && self.bytes[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
            if self.pos + 1 < len && self.bytes[self.pos] == b'/' && self.bytes[self.pos + 1] == b'/'
            {
                self.pos += 2;
                while self.pos < len && self.bytes[self.pos] != b'\n' {
                    self.pos += 1;
                }
                continue;
            }
            if self.pos + 1 < len && self.bytes[self.pos] == b'/' && self.bytes[self.pos + 1] == b'*'
            {
                self.pos += 2;
                let mut closed = false;
                while self.pos + 1 < len {
                    if self.bytes[self.pos] == b'*' && self.bytes[self.pos + 1] == b'/' {
                        self.pos += 2;
                        closed = true;
                        break;
                    }
                    self.pos += 1;
                }
                if !closed {
                    return Err("JSONC_UNCLOSED_COMMENT".to_owned());
                }
                continue;
            }
            break;
        }
        Ok(())
    }

    fn parse_string_literal(&mut self) -> Result<(usize, usize, String), String> {
        self.skip_ws_and_comments()?;
        if self.pos >= self.bytes.len() || self.bytes[self.pos] != b'"' {
            return Err("JSONC_EXPECTED_STRING".to_owned());
        }
        let start = self.pos;
        self.pos += 1;
        let mut escaped = false;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                let end = self.pos;
                let decoded: String = serde_json::from_str(&self.src[start..end])
                    .map_err(|_| "JSONC_INVALID_STRING".to_owned())?;
                return Ok((start, end, decoded));
            }
        }
        Err("JSONC_UNTERMINATED_STRING".to_owned())
    }

    fn parse_object(&mut self) -> Result<ObjectSpan, String> {
        self.skip_ws_and_comments()?;
        if self.pos >= self.bytes.len() || self.bytes[self.pos] != b'{' {
            return Err("JSONC_EXPECTED_OBJECT".to_owned());
        }
        let open_brace = self.pos;
        self.pos += 1;
        let mut members = Vec::new();
        loop {
            self.skip_ws_and_comments()?;
            if self.pos >= self.bytes.len() {
                return Err("JSONC_UNCLOSED_OBJECT".to_owned());
            }
            if self.bytes[self.pos] == b'}' {
                let close_brace = self.pos;
                self.pos += 1;
                return Ok(ObjectSpan {
                    open_brace,
                    close_brace,
                    members,
                });
            }
            let (key_start, _, key) = self.parse_string_literal()?;
            self.skip_ws_and_comments()?;
            if self.pos >= self.bytes.len() || self.bytes[self.pos] != b':' {
                return Err("JSONC_EXPECTED_COLON".to_owned());
            }
            self.pos += 1;
            self.skip_ws_and_comments()?;
            let value_start = self.pos;
            let value_obj = self.parse_value()?;
            let value_end = self.pos;
            self.skip_ws_and_comments()?;
            let trailing_comma = if self.pos < self.bytes.len() && self.bytes[self.pos] == b',' {
                let comma_pos = self.pos;
                self.pos += 1;
                Some(comma_pos)
            } else {
                None
            };
            members.push(MemberSpan {
                key,
                key_start,
                value_start,
                value_end,
                trailing_comma,
                value_obj,
            });
            if trailing_comma.is_none() {
                self.skip_ws_and_comments()?;
                if self.pos >= self.bytes.len() || self.bytes[self.pos] != b'}' {
                    return Err("JSONC_EXPECTED_COMMA_OR_END".to_owned());
                }
            }
        }
    }

    fn parse_array(&mut self) -> Result<(), String> {
        self.pos += 1; // skip '['
        loop {
            self.skip_ws_and_comments()?;
            if self.pos >= self.bytes.len() {
                return Err("JSONC_UNCLOSED_ARRAY".to_owned());
            }
            if self.bytes[self.pos] == b']' {
                self.pos += 1;
                return Ok(());
            }
            let _ = self.parse_value()?;
            self.skip_ws_and_comments()?;
            if self.pos < self.bytes.len() && self.bytes[self.pos] == b',' {
                self.pos += 1;
            } else if self.pos < self.bytes.len() && self.bytes[self.pos] == b']' {
                self.pos += 1;
                return Ok(());
            } else {
                return Err("JSONC_EXPECTED_ARRAY_DELIM".to_owned());
            }
        }
    }

    fn parse_value(&mut self) -> Result<Option<ObjectSpan>, String> {
        self.skip_ws_and_comments()?;
        if self.pos >= self.bytes.len() {
            return Err("JSONC_UNEXPECTED_EOF".to_owned());
        }
        match self.bytes[self.pos] {
            b'{' => Ok(Some(self.parse_object()?)),
            b'[' => {
                self.parse_array()?;
                Ok(None)
            }
            b'"' => {
                let _ = self.parse_string_literal()?;
                Ok(None)
            }
            _ => {
                let start = self.pos;
                while self.pos < self.bytes.len() {
                    let b = self.bytes[self.pos];
                    if b.is_ascii_whitespace() || matches!(b, b',' | b'}' | b']' | b'/') {
                        break;
                    }
                    self.pos += 1;
                }
                if self.pos == start {
                    return Err("JSONC_INVALID_TOKEN".to_owned());
                }
                Ok(None)
            }
        }
    }
}

fn line_indent_at(src: &str, byte_pos: usize) -> String {
    let prefix = &src[..byte_pos.min(src.len())];
    let line_start = prefix.rfind('\n').map_or(0, |idx| idx + 1);
    prefix[line_start..]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

fn indent_multiline_json(val: &Value, base_indent: &str) -> Result<String, String> {
    let pretty =
        serde_json::to_string_pretty(val).map_err(|_| "MCP_CONFIG_ENCODE_FAILED".to_owned())?;
    let mut lines = pretty.lines();
    let Some(first) = lines.next() else {
        return Ok(pretty);
    };
    let mut out = String::from(first);
    for line in lines {
        out.push('\n');
        out.push_str(base_indent);
        out.push_str(line);
    }
    Ok(out)
}

fn wrap_nested_value(remaining_path: &[&str], entry_key: &str, value: &Value) -> Value {
    let mut cur = value.clone();
    let mut map = Map::new();
    map.insert(entry_key.to_owned(), cur);
    cur = Value::Object(map);
    for seg in remaining_path.iter().rev() {
        let mut parent = Map::new();
        parent.insert((*seg).to_owned(), cur);
        cur = Value::Object(parent);
    }
    cur
}

fn remove_nested_key(cur: &mut Value, path: &[&str], entry_key: &str) {
    match path.split_first() {
        Some((seg, rest)) => {
            if let Some(next) = cur.get_mut(*seg) {
                remove_nested_key(next, rest, entry_key);
            }
        }
        None => {
            if let Some(obj) = cur.as_object_mut() {
                obj.remove(entry_key);
            }
        }
    }
}

fn patch_plain_json(
    mut root: Value,
    container_path: &[&str],
    entry_key: &str,
    new_value: Option<&Value>,
) -> Result<String, String> {
    if let Some(val) = new_value {
        let mut cur = &mut root;
        for seg in container_path {
            if !cur.is_object() {
                *cur = json!({});
            }
            let obj = cur.as_object_mut().unwrap();
            let entry = obj.entry((*seg).to_owned()).or_insert_with(|| json!({}));
            if !entry.is_object() {
                *entry = json!({});
            }
            cur = entry;
        }
        if let Some(obj) = cur.as_object_mut() {
            obj.insert(entry_key.to_owned(), val.clone());
        }
    } else {
        remove_nested_key(&mut root, container_path, entry_key);
    }
    let rendered =
        serde_json::to_string_pretty(&root).map_err(|_| "MCP_CONFIG_ENCODE_FAILED".to_owned())?;
    Ok(format!("{rendered}\n"))
}

fn verify_round_trip(
    before: &Value,
    patched_raw: &str,
    container_path: &[&str],
    entry_key: &str,
    new_value: Option<&Value>,
) -> Result<(), String> {
    let after = parse_jsonc_object(patched_raw).map_err(|_| "JSONC_PATCH_VERIFY_FAILED".to_owned())?;
    match new_value {
        Some(expected) => {
            let actual = get_nested_value(&after, container_path, entry_key)
                .ok_or_else(|| "JSONC_PATCH_VERIFY_FAILED".to_owned())?;
            if actual != expected {
                return Err("JSONC_PATCH_VERIFY_FAILED".to_owned());
            }
        }
        None => {
            if get_nested_value(&after, container_path, entry_key).is_some() {
                return Err("JSONC_PATCH_VERIFY_FAILED".to_owned());
            }
        }
    }
    // Verify all other sibling root keys survived intact.
    if let (Some(b_obj), Some(a_obj)) = (before.as_object(), after.as_object()) {
        let top_target = container_path.first().copied().unwrap_or(entry_key);
        for (k, v) in b_obj {
            if k != top_target && a_obj.get(k) != Some(v) {
                return Err("JSONC_PATCH_VERIFY_FAILED".to_owned());
            }
        }
    }
    Ok(())
}

/// Safely insert, update, or remove `container_path...entry_key` in a JSON or JSONC file.
/// Preserves comments & formatting in JSONC files and fails closed if verification fails.
pub fn patch_jsonc_nested_entry(
    raw: &str,
    container_path: &[&str],
    entry_key: &str,
    new_value: Option<&Value>,
) -> Result<String, String> {
    let before = parse_jsonc_object(raw)?;
    if raw.trim().is_empty() || !has_jsonc_comments(raw) {
        return patch_plain_json(before, container_path, entry_key, new_value);
    }

    let mut parser = SpanParser::new(raw);
    let root_span = parser.parse_object()?;

    // Walk down existing containers along `container_path`.
    let mut cur_span = &root_span;
    let mut matched_depth = 0usize;
    for seg in container_path {
        let next = cur_span
            .members
            .iter()
            .find(|m| m.key == *seg)
            .and_then(|m| m.value_obj.as_ref());
        if let Some(obj) = next {
            cur_span = obj;
            matched_depth += 1;
        } else {
            break;
        }
    }

    let patched = if matched_depth == container_path.len() {
        // Container exists!
        if let Some(idx) = cur_span.members.iter().position(|m| m.key == entry_key) {
            let member = &cur_span.members[idx];
            match new_value {
                Some(val) => {
                    let member_indent = line_indent_at(raw, member.key_start);
                    let formatted = indent_multiline_json(val, &member_indent)?;
                    let mut out = String::with_capacity(raw.len() + formatted.len());
                    out.push_str(&raw[..member.value_start]);
                    out.push_str(&formatted);
                    out.push_str(&raw[member.value_end..]);
                    out
                }
                None => {
                    // Remove member cleanly along with its separating comma.
                    let mut cut_start = member.key_start;
                    let mut cut_end = member.value_end;
                    if let Some(comma) = member.trailing_comma {
                        cut_end = comma + 1;
                    } else if idx > 0 {
                        if let Some(prev_comma) = cur_span.members[idx - 1].trailing_comma {
                            // Remove the previous member's trailing comma without losing comments between prev and cur.
                            let mut out = String::with_capacity(raw.len());
                            out.push_str(&raw[..prev_comma]);
                            out.push_str(&raw[prev_comma + 1..cut_start]);
                            out.push_str(&raw[cut_end..]);
                            verify_round_trip(&before, &out, container_path, entry_key, new_value)?;
                            return Ok(out);
                        }
                    }
                    // Trim leading indentation spaces on the same line if the removed member owned the line.
                    while cut_start > 0 && matches!(raw.as_bytes()[cut_start - 1], b' ' | b'\t') {
                        cut_start -= 1;
                    }
                    if cut_end < raw.len() && raw.as_bytes()[cut_end] == b'\r' {
                        cut_end += 1;
                    }
                    if cut_end < raw.len() && raw.as_bytes()[cut_end] == b'\n' {
                        cut_end += 1;
                    }
                    let mut out = String::with_capacity(raw.len());
                    out.push_str(&raw[..cut_start]);
                    out.push_str(&raw[cut_end..]);
                    out
                }
            }
        } else {
            // Entry does not exist in container.
            let Some(val) = new_value else {
                return Ok(raw.to_owned());
            };
            insert_member_into_object(raw, cur_span, entry_key, val)?
        }
    } else {
        // Container does not exist yet.
        let Some(val) = new_value else {
            return Ok(raw.to_owned());
        };
        let insert_key = container_path[matched_depth];
        let wrapped = wrap_nested_value(&container_path[matched_depth + 1..], entry_key, val);
        // Guard against non-object existing key with same name.
        if cur_span.members.iter().any(|m| m.key == insert_key) {
            return Err("JSONC_CONTAINER_NOT_OBJECT".to_owned());
        }
        insert_member_into_object(raw, cur_span, insert_key, &wrapped)?
    };

    verify_round_trip(&before, &patched, container_path, entry_key, new_value)?;
    Ok(patched)
}

fn insert_member_into_object(
    raw: &str,
    obj: &ObjectSpan,
    key: &str,
    val: &Value,
) -> Result<String, String> {
    let close_indent = line_indent_at(raw, obj.close_brace);
    let member_indent = obj
        .members
        .last()
        .map(|m| line_indent_at(raw, m.key_start))
        .unwrap_or_else(|| format!("{close_indent}  "));
    let key_json =
        serde_json::to_string(key).map_err(|_| "MCP_CONFIG_ENCODE_FAILED".to_owned())?;
    let val_json = indent_multiline_json(val, &member_indent)?;

    let mut out = String::with_capacity(raw.len() + val_json.len() + 64);
    if let Some(last) = obj.members.last() {
        if last.trailing_comma.is_some() {
            // Already has trailing comma; insert right before closing brace line.
            let insert_at = line_start_of(raw, obj.close_brace).max(obj.open_brace + 1);
            out.push_str(&raw[..insert_at]);
            out.push_str(&format!("{member_indent}{key_json}: {val_json}\n"));
            out.push_str(&raw[insert_at..]);
        } else {
            // Append comma immediately after last member's value (preserving any inline comment after it!).
            let insert_at = line_start_of(raw, obj.close_brace).max(last.value_end);
            out.push_str(&raw[..last.value_end]);
            out.push(',');
            out.push_str(&raw[last.value_end..insert_at]);
            if !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&format!("{member_indent}{key_json}: {val_json}\n"));
            out.push_str(&raw[insert_at..]);
        }
    } else {
        // Empty `{}` container.
        out.push_str(&raw[..obj.open_brace + 1]);
        out.push_str(&format!("\n{member_indent}{key_json}: {val_json}\n{close_indent}"));
        out.push_str(&raw[obj.close_brace..]);
    }
    Ok(out)
}

fn line_start_of(src: &str, byte_pos: usize) -> usize {
    let prefix = &src[..byte_pos.min(src.len())];
    prefix.rfind('\n').map_or(0, |idx| idx + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn preserves_comments_when_inserting_updating_and_removing_in_opencode_jsonc() {
        let raw = r#"{
  // Top user comment must stay intact
  "$schema": "https://opencode.ai/config.json",
  /* Multi-line
     block comment */
  "mcp": {
    // Existing server comment
    "context7": {
      "type": "local",
      "command": ["npx", "-y", "context7"],
    },
  },
}
"#;
        let helm_entry = json!({
            "type": "local",
            "command": ["D:\\Helm\\helm.exe", "--mcp-server"],
            "enabled": true
        });
        let inserted = patch_jsonc_nested_entry(raw, &["mcp"], "helm", Some(&helm_entry)).unwrap();
        assert!(inserted.contains("// Top user comment must stay intact"));
        assert!(inserted.contains("/* Multi-line"));
        assert!(inserted.contains("// Existing server comment"));
        let parsed = parse_jsonc_object(&inserted).unwrap();
        assert_eq!(parsed["mcp"]["helm"], helm_entry);
        assert_eq!(parsed["mcp"]["context7"]["type"], "local");

        // Update existing entry
        let updated_entry = json!({
            "type": "local",
            "command": ["E:\\New\\helm.exe", "--mcp-server"],
            "enabled": true
        });
        let updated =
            patch_jsonc_nested_entry(&inserted, &["mcp"], "helm", Some(&updated_entry)).unwrap();
        assert!(updated.contains("// Top user comment must stay intact"));
        assert_eq!(
            parse_jsonc_object(&updated).unwrap()["mcp"]["helm"],
            updated_entry
        );

        // Remove entry
        let removed = patch_jsonc_nested_entry(&updated, &["mcp"], "helm", None).unwrap();
        assert!(removed.contains("// Top user comment must stay intact"));
        assert!(removed.contains("// Existing server comment"));
        let after = parse_jsonc_object(&removed).unwrap();
        assert!(after["mcp"].get("helm").is_none());
        assert_eq!(after["mcp"]["context7"]["type"], "local");
    }

    #[test]
    fn inserts_missing_container_into_jsonc_without_trailing_comma() {
        let raw = r#"{
  // MiMo Code config
  "$schema": "https://mimo.xiaomi.com/mimocode/schema.json"
}
"#;
        let helm_entry = json!({ "type": "local", "command": ["helm.exe", "--mcp-server"], "enabled": true });
        let patched = patch_jsonc_nested_entry(raw, &["mcp"], "helm", Some(&helm_entry)).unwrap();
        assert!(patched.contains("// MiMo Code config"));
        let parsed = parse_jsonc_object(&patched).unwrap();
        assert_eq!(parsed["mcp"]["helm"], helm_entry);
        assert_eq!(parsed["$schema"], "https://mimo.xiaomi.com/mimocode/schema.json");
    }

    #[test]
    fn handles_nested_zcode_mcp_servers_path() {
        let raw = r#"{"plugins": [], "mcp": {"servers": {"node_repl": {"command": "node", "args": []}}}}"#;
        let helm_entry = json!({ "command": "helm.exe", "args": ["--mcp-server"] });
        let patched =
            patch_jsonc_nested_entry(raw, &["mcp", "servers"], "helm", Some(&helm_entry)).unwrap();
        let parsed = parse_jsonc_object(&patched).unwrap();
        assert_eq!(parsed["mcp"]["servers"]["helm"], helm_entry);
        assert_eq!(parsed["mcp"]["servers"]["node_repl"]["command"], "node");

        let removed = patch_jsonc_nested_entry(&patched, &["mcp", "servers"], "helm", None).unwrap();
        let after = parse_jsonc_object(&removed).unwrap();
        assert!(after["mcp"]["servers"].get("helm").is_none());
        assert_eq!(after["mcp"]["servers"]["node_repl"]["command"], "node");
    }

    #[test]
    fn fails_closed_on_malformed_jsonc() {
        let broken = "{ // broken\n  \"mcp\": { ";
        let err = patch_jsonc_nested_entry(broken, &["mcp"], "helm", Some(&json!({}))).unwrap_err();
        assert_eq!(err, "MCP_CONFIG_INVALID_JSON");
    }
}
