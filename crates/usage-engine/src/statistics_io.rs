use serde_json::{Map, Value};
use std::fs::File;
use std::io::Read;
use std::path::Path;

pub const DEFAULT_CHUNK_SIZE: usize = 65536;
pub const DEFAULT_THRESHOLD: u64 = 4 * 1024 * 1024;

const INVALID: &str = "INVALID_SAVED_JSON";

pub fn read_statistics(file: &Path, chunk_size: usize, threshold: u64) -> Result<Value, String> {
    if chunk_size < 1 || chunk_size > 1_048_576 {
        return Err("INVALID_JSON_CHUNK_SIZE".to_string());
    }
    let mut handle = File::open(file).map_err(|e| io_code(&e))?;
    let size = handle.metadata().map_err(|e| io_code(&e))?.len();
    if size < threshold {
        let mut text = String::new();
        handle.read_to_string(&mut text).map_err(|e| io_code(&e))?;
        return serde_json::from_str(&text).map_err(|_| INVALID.to_string());
    }
    scan(Box::new(handle), chunk_size)
}

pub enum StreamedStatistics {
    Object {
        meta: Map<String, Value>,
        records_was_object: bool,
    },
    NonObject(Value),
}

/// Streams `statistics.json`, invoking `on_record(id, record)` for every entry inside
/// the top-level `"records"` object so large ledgers migrate into SQLite with O(1) RAM.
/// Preserves exact I/O vs corrupt JSON error codes identical to `read_statistics`.
pub fn stream_statistics<F>(
    file: &Path,
    chunk_size: usize,
    mut on_record: F,
) -> Result<StreamedStatistics, String>
where
    F: FnMut(String, Value) -> Result<(), String>,
{
    if chunk_size < 1 || chunk_size > 1_048_576 {
        return Err("INVALID_JSON_CHUNK_SIZE".to_string());
    }
    let handle = File::open(file).map_err(|e| io_code(&e))?;
    let mut scanner = Scanner {
        handle: Box::new(handle),
        chunk_size,
        chunk: String::new(),
        offset: 0,
        ended: false,
        pending: Vec::new(),
        failure: None,
    };
    let parsed = (|| -> Result<StreamedStatistics, String> {
        scanner.whitespace();
        let out = if scanner.peek() == Some('{') {
            let mut records_was_object = false;
            let meta = scanner.stream_root_object(&mut records_was_object, &mut on_record)?;
            StreamedStatistics::Object {
                meta,
                records_was_object,
            }
        } else {
            StreamedStatistics::NonObject(scanner.token(false)?)
        };
        scanner.whitespace();
        if scanner.peek().is_some() {
            return Err(INVALID.to_string());
        }
        Ok(out)
    })();
    match scanner.failure {
        Some(code) => Err(code),
        None => parsed,
    }
}

fn scan(handle: Box<dyn Read>, chunk_size: usize) -> Result<Value, String> {
    let mut scanner = Scanner { handle, chunk_size, chunk: String::new(), offset: 0, ended: false, pending: Vec::new(), failure: None };
    let parsed = (|| {
        scanner.whitespace();
        let value = if scanner.peek() == Some('{') {
            Value::Object(scanner.object(true)?)
        } else {
            scanner.token(false)?
        };
        scanner.whitespace();
        if scanner.peek().is_some() {
            return Err(INVALID.to_string());
        }
        Ok(value)
    })();
    // A read failure is never EOF and never corrupt content: it must surface
    // as its own I/O code so callers keep the old bytes instead of quarantining.
    match scanner.failure {
        Some(code) => Err(code),
        None => parsed,
    }
}

fn io_code(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => "ENOENT".to_string(),
        _ => error.raw_os_error().map(|c| c.to_string()).unwrap_or_else(|| "EIO".to_string()),
    }
}

struct Scanner {
    handle: Box<dyn Read>,
    chunk_size: usize,
    chunk: String,
    offset: usize,
    ended: bool,
    pending: Vec<u8>,
    failure: Option<String>,
}

impl Scanner {
    fn refill(&mut self) -> bool {
        while self.offset == self.chunk.len() && !self.ended {
            let mut buffer = vec![0u8; self.chunk_size];
            let n = match self.handle.read(&mut buffer) {
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    self.failure = Some(io_code(&e));
                    self.ended = true;
                    self.chunk.clear();
                    self.offset = 0;
                    break;
                }
            };
            if n == 0 {
                self.ended = true;
                if !self.pending.is_empty() {
                    self.chunk.push('\u{fffd}');
                    self.pending.clear();
                } else {
                    self.chunk.clear();
                }
                self.offset = 0;
                break;
            }
            self.pending.extend_from_slice(&buffer[..n]);
            let valid = match std::str::from_utf8(&self.pending) {
                Ok(text) => {
                    self.chunk = text.to_string();
                    self.pending.clear();
                    self.chunk.len()
                }
                Err(e) => {
                    let up_to = e.valid_up_to();
                    self.chunk = std::str::from_utf8(&self.pending[..up_to]).unwrap().to_string();
                    self.pending.drain(..up_to);
                    self.chunk.len()
                }
            };
            let _ = valid;
            self.offset = 0;
        }
        self.offset < self.chunk.len()
    }

    fn peek(&mut self) -> Option<char> {
        if self.refill() {
            self.chunk[self.offset..].chars().next()
        } else {
            None
        }
    }

    fn whitespace(&mut self) {
        while matches!(self.peek(), Some(' ' | '\n' | '\r' | '\t')) {
            self.offset += 1;
        }
    }

    fn require_char(&mut self, expected: char) -> Result<(), String> {
        self.whitespace();
        if self.peek() != Some(expected) {
            return Err(INVALID.to_string());
        }
        self.offset += 1;
        Ok(())
    }

    fn token(&mut self, string_only: bool) -> Result<Value, String> {
        self.whitespace();
        if string_only && self.peek() != Some('"') {
            return Err(INVALID.to_string());
        }
        let mut parts = String::new();
        let mut quoted = false;
        let mut escaped = false;
        let mut depth = 0i32;
        let mut start = self.offset;
        loop {
            if self.offset == self.chunk.len() {
                parts.push_str(&self.chunk[start..]);
                if !self.refill() {
                    start = self.offset;
                    break;
                }
                start = self.offset;
            }
            let ch = self.chunk[self.offset..].chars().next().unwrap();
            if !quoted && !string_only && depth == 0 && (ch == ',' || ch == '}') {
                break;
            }
            self.offset += ch.len_utf8();
            if quoted {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    quoted = false;
                    if string_only {
                        break;
                    }
                }
            } else if ch == '"' {
                quoted = true;
            } else if ch == '{' || ch == '[' {
                depth += 1;
            } else if ch == '}' || ch == ']' {
                depth -= 1;
            }
        }
        parts.push_str(&self.chunk[start..self.offset]);
        serde_json::from_str(&parts).map_err(|_| INVALID.to_string())
    }

    fn stream_root_object<F>(
        &mut self,
        records_was_object: &mut bool,
        on_record: &mut F,
    ) -> Result<Map<String, Value>, String>
    where
        F: FnMut(String, Value) -> Result<(), String>,
    {
        self.require_char('{')?;
        let mut result = Map::new();
        self.whitespace();
        if self.peek() == Some('}') {
            self.offset += 1;
            return Ok(result);
        }
        loop {
            let key = match self.token(true)? {
                Value::String(text) => text,
                _ => return Err(INVALID.to_string()),
            };
            self.require_char(':')?;
            self.whitespace();
            if key == "records" && self.peek() == Some('{') {
                *records_was_object = true;
                self.stream_record_map(on_record)?;
                result.insert(key, Value::Object(Map::new()));
            } else {
                let value = self.token(false)?;
                if key == "records" {
                    *records_was_object = false;
                }
                result.insert(key, value);
            }
            self.whitespace();
            if self.peek() == Some('}') {
                self.offset += 1;
                return Ok(result);
            }
            self.require_char(',')?;
        }
    }

    fn stream_record_map<F>(&mut self, on_record: &mut F) -> Result<(), String>
    where
        F: FnMut(String, Value) -> Result<(), String>,
    {
        self.require_char('{')?;
        self.whitespace();
        if self.peek() == Some('}') {
            self.offset += 1;
            return Ok(());
        }
        loop {
            let key = match self.token(true)? {
                Value::String(text) => text,
                _ => return Err(INVALID.to_string()),
            };
            self.require_char(':')?;
            self.whitespace();
            let value = self.token(false)?;
            on_record(key, value)?;
            self.whitespace();
            if self.peek() == Some('}') {
                self.offset += 1;
                return Ok(());
            }
            self.require_char(',')?;
        }
    }

    fn object(&mut self, root: bool) -> Result<Map<String, Value>, String> {
        self.require_char('{')?;
        let mut result = Map::new();
        self.whitespace();
        if self.peek() == Some('}') {
            self.offset += 1;
            return Ok(result);
        }
        loop {
            let key = match self.token(true)? {
                Value::String(text) => text,
                _ => return Err(INVALID.to_string()),
            };
            self.require_char(':')?;
            self.whitespace();
            let value = if root && key == "records" && self.peek() == Some('{') {
                Value::Object(self.object(false)?)
            } else {
                self.token(false)?
            };
            result.insert(key, value);
            self.whitespace();
            if self.peek() == Some('}') {
                self.offset += 1;
                return Ok(result);
            }
            self.require_char(',')?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error, ErrorKind};

    struct ScriptedReader {
        data: Vec<u8>,
        pos: usize,
        fail_at: Option<usize>,
        interrupt_at: Option<usize>,
        interrupted: bool,
    }

    impl ScriptedReader {
        fn new(data: &[u8]) -> Self {
            Self { data: data.to_vec(), pos: 0, fail_at: None, interrupt_at: None, interrupted: false }
        }
    }

    impl Read for ScriptedReader {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            if let Some(at) = self.interrupt_at {
                if self.pos >= at && !self.interrupted {
                    self.interrupted = true;
                    return Err(Error::from(ErrorKind::Interrupted));
                }
            }
            if let Some(at) = self.fail_at {
                if self.pos >= at {
                    return Err(Error::from_raw_os_error(5));
                }
            }
            let n = buffer.len().min(self.data.len() - self.pos);
            buffer[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
            self.pos += n;
            Ok(n)
        }
    }

    #[test]
    fn scanner_io_failure_after_complete_value_is_not_eof() {
        let mut reader = ScriptedReader::new(b"{\"a\":1}");
        reader.fail_at = Some(4);
        let error = scan(Box::new(reader), 4).unwrap_err();
        assert_eq!(error, "5", "an I/O failure must surface as its own code, not a parsed value");
    }

    #[test]
    fn scanner_io_failure_mid_token_is_not_corrupt_json() {
        let mut reader = ScriptedReader::new(b"{\"a\":123456789}");
        reader.fail_at = Some(8);
        let error = scan(Box::new(reader), 4).unwrap_err();
        assert_eq!(error, "5", "a read failure must not be reported as INVALID_SAVED_JSON");
    }

    #[test]
    fn scanner_interrupted_read_retries() {
        let mut reader = ScriptedReader::new(b"{\"a\":1}");
        reader.interrupt_at = Some(4);
        let value = scan(Box::new(reader), 4).unwrap();
        assert_eq!(value, serde_json::json!({"a": 1}));
    }
}