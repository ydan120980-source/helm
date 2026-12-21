use same_file::Handle;
use serde_json::Value;
use std::{
    fmt,
    fs::{self, File, Metadata},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    ops::ControlFlow,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const CHUNK: usize = 256 * 1024;
const PREFILTER_CHUNK: usize = 64 * 1024;

std::thread_local! {
    static PREFILTER_SCRATCH: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[derive(Debug)]
pub enum LineError {
    SizeOrLink,
    Busy,
    InvalidOffset,
    Io(io::Error),
}

impl fmt::Display for LineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SizeOrLink => formatter.write_str("SOURCE_SIZE_OR_LINK"),
            Self::Busy => formatter.write_str("SOURCE_BUSY"),
            Self::InvalidOffset => formatter.write_str("TRANSCRIPT_PART_INVALID"),
            Self::Io(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for LineError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for LineError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// A byte range in the current, request-local source generation, including its LF if present.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineSpan {
    pub offset: u64,
    pub length: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SourceEpoch {
    pub length: u64,
    pub modified: SystemTime,
    created: Option<SystemTime>,
}

impl SourceEpoch {
    fn from_metadata(meta: &Metadata) -> io::Result<Self> {
        Ok(Self {
            length: meta.len(),
            modified: meta.modified()?,
            created: meta.created().ok(),
        })
    }

    pub(crate) fn rounded_ms(&self) -> i64 {
        let nanos = match self.modified.duration_since(UNIX_EPOCH) {
            Ok(duration) => duration.as_nanos() as i128,
            Err(error) => -(error.duration().as_nanos() as i128),
        };
        ((nanos + 500_000).div_euclid(1_000_000)) as i64
    }
}

pub(crate) fn epoch(path: &Path) -> Result<SourceEpoch, LineError> {
    let meta = fs::symlink_metadata(path)?;
    if !regular(&meta) {
        return Err(LineError::SizeOrLink);
    }
    Ok(SourceEpoch::from_metadata(&meta)?)
}

/// One buffered reader over a policy-approved source path. No parsed rows are retained.
pub struct JsonlReader {
    path: PathBuf,
    identity: Handle,
    before: Metadata,
    generation: SourceEpoch,
    reader: Input,
    offset: u64,
    line: Vec<u8>,
    limit: u64,
}

enum Input {
    Plain(BufReader<File>),
    Compressed {
        stream: Box<dyn BufRead>,
        complete: u64,
    },
}

impl Input {
    fn buffered(&mut self) -> &mut dyn BufRead {
        match self {
            Self::Plain(file) => file,
            Self::Compressed { stream, .. } => &mut **stream,
        }
    }

    fn decoded(file: &File, complete: u64) -> io::Result<Box<dyn BufRead>> {
        let mut file = file.try_clone()?;
        file.seek(SeekFrom::Start(0))?;
        let input = file.take(complete);
        if complete == 0 {
            return Ok(Box::new(BufReader::new(input)));
        }
        let mut decoder = zstd::stream::read::Decoder::new(input)?;
        decoder.window_log_max(crate::zstd_frame::DEFAULT_ZSTD_WINDOW_LOG_MAX)?;
        Ok(Box::new(BufReader::with_capacity(CHUNK, decoder)))
    }
}

fn regular(metadata: &Metadata) -> bool {
    crate::fs_safe::is_regular_metadata(metadata)
}

fn open_regular(path: &Path) -> io::Result<File> {
    crate::fs_safe::open_regular_read(path)
}

fn same_snapshot(first: &Metadata, second: &Metadata) -> bool {
    regular(second)
        && first.len() == second.len()
        && matches!((first.modified(), second.modified()), (Ok(first), Ok(second)) if first == second)
}

impl JsonlReader {
    /// Open a bounded JSONL file without following file links on Windows.
    pub fn open(path: &Path, max_bytes: u64) -> Result<Self, LineError> {
        let before = fs::symlink_metadata(path)?;
        if !regular(&before) || before.len() > max_bytes {
            return Err(LineError::SizeOrLink);
        }
        let file = open_regular(path)?;
        let generation = SourceEpoch::from_metadata(&before)?;
        let identity = Handle::from_file(file.try_clone()?)?;
        let buf_cap = (generation.length as usize).clamp(4096, CHUNK);
        let reader = Self {
            path: path.to_owned(),
            identity,
            before,
            generation,
            reader: Input::Plain(BufReader::with_capacity(buf_cap, file)),
            offset: 0,
            line: Vec::new(),
            limit: generation.length,
        };
        reader.verify()?;
        Ok(reader)
    }

    pub(crate) fn open_compressed(path: &Path, max_bytes: u64) -> Result<Self, LineError> {
        let mut reader = Self::open(path, max_bytes)?;
        let Input::Plain(file) = &mut reader.reader else {
            return Err(LineError::SizeOrLink);
        };
        let complete = crate::zstd_frame::complete_frames(file, reader.generation.length)?;
        reader.reader = Input::Compressed {
            stream: Input::decoded(reader.identity.as_file(), complete)?,
            complete,
        };
        reader.limit = max_bytes;
        reader.verify()?;
        Ok(reader)
    }

    pub(crate) fn epoch(&self) -> SourceEpoch {
        self.generation
    }

    pub(crate) fn rewind(&mut self) -> Result<(), LineError> {
        self.seek_to(0)
    }

    pub(crate) fn read_prefix(&mut self, bytes: usize) -> Result<Vec<u8>, LineError> {
        self.rewind()?;
        let mut prefix = Vec::with_capacity(bytes);
        self.reader
            .buffered()
            .take(self.limit.min(bytes as u64))
            .read_to_end(&mut prefix)?;
        self.verify()?;
        self.offset = prefix.len() as u64;
        Ok(prefix)
    }

    pub(crate) fn read_document(&mut self) -> Result<Option<Value>, LineError> {
        self.rewind()?;
        let length = self.generation.length;
        let mut input = self.reader.buffered().take(length);
        let mut decoded = serde_json::Deserializer::from_reader(&mut input);
        use serde::Deserialize;
        let value = Value::deserialize(&mut decoded)
            .and_then(|value| {
                decoded.end()?;
                Ok(value)
            })
            .ok();
        self.offset = length - input.limit();
        self.verify()?;
        Ok(value)
    }

    pub(crate) fn contains_folded(
        &mut self,
        forms: &[String],
        mut remaining: impl FnMut() -> bool,
    ) -> Result<bool, LineError> {
        if forms.is_empty() {
            self.verify()?;
            return Ok(true);
        }
        self.rewind()?;
        let overlap = forms
            .iter()
            .map(String::len)
            .max()
            .unwrap_or_default()
            .saturating_mul(4)
            + 8;
        let all_ascii = forms.iter().all(|f| f.is_ascii());
        let finders: Vec<memchr::memmem::Finder<'_>> = if all_ascii {
            forms
                .iter()
                .map(|form| memchr::memmem::Finder::new(form.as_bytes()))
                .collect()
        } else {
            Vec::new()
        };
        let found = PREFILTER_SCRATCH.with(|cell| -> Result<bool, LineError> {
            let mut scratch = cell.borrow_mut();
            let chunk = (self.limit as usize).clamp(4096, PREFILTER_CHUNK);
            let need = chunk + overlap;
            if scratch.len() < need {
                scratch.resize(need, 0);
            }
            let mut tail_len = 0usize;
            let mut left = self.limit;
            let mut matched = false;
            while left > 0 && remaining() {
                let to_read = (left as usize).min(chunk);
                let read = match &mut self.reader {
                    Input::Plain(buf) => buf.get_mut().read(&mut scratch[tail_len..tail_len + to_read])?,
                    Input::Compressed { stream, .. } => stream.read(&mut scratch[tail_len..tail_len + to_read])?,
                };
                if read == 0 {
                    break;
                }
                self.offset = self.offset.saturating_add(read as u64);
                left = left.saturating_sub(read as u64);
                let valid = tail_len + read;
                if all_ascii {
                    // Tail bytes were already lowercased on the previous iteration; fold only new bytes in-place.
                    scratch[tail_len..valid].make_ascii_lowercase();
                    if finders
                        .iter()
                        .any(|finder| finder.find(&scratch[..valid]).is_some())
                    {
                        matched = true;
                        break;
                    }
                } else {
                    let text = String::from_utf8_lossy(&scratch[..valid]).to_lowercase();
                    if forms.iter().any(|form| text.contains(form)) {
                        matched = true;
                        break;
                    }
                }
                let keep = valid.min(overlap);
                scratch.copy_within(valid - keep..valid, 0);
                tail_len = keep;
            }
            // Keep thread-local scratch bounded so huge queries never pin excess RAM.
            if scratch.capacity() > PREFILTER_CHUNK + 16 * 1024 {
                scratch.clear();
                scratch.shrink_to(PREFILTER_CHUNK + 4096);
            }
            Ok(matched)
        })?;
        self.verify()?;
        Ok(found)
    }

    /// Check identity and metadata using both the live handle and the current path.
    pub fn verify(&self) -> Result<(), LineError> {
        let live = self
            .identity
            .as_file()
            .metadata()
            .map_err(|_| LineError::Busy)?;
        let named = fs::symlink_metadata(&self.path).map_err(|_| LineError::Busy)?;
        if !same_snapshot(&self.before, &live) || !same_snapshot(&self.before, &named) {
            return Err(LineError::Busy);
        }
        let current = Handle::from_file(open_regular(&self.path).map_err(|_| LineError::Busy)?)
            .map_err(|_| LineError::Busy)?;
        let metadata = current.as_file().metadata().map_err(|_| LineError::Busy)?;
        if current != self.identity || !same_snapshot(&self.before, &metadata) {
            return Err(LineError::Busy);
        }
        Ok(())
    }

    fn next_line(&mut self) -> Result<Option<LineSpan>, LineError> {
        let compressed = matches!(self.reader, Input::Compressed { .. });
        let remaining = self.limit - self.offset;
        if remaining == 0 {
            if compressed {
                return Err(LineError::SizeOrLink);
            }
            return Ok(None);
        }
        self.line.clear();
        let offset = self.offset;
        let count = self
            .reader
            .buffered()
            .take(remaining)
            .read_until(b'\n', &mut self.line)?;
        if count == 0 {
            if compressed {
                return Ok(None);
            }
            return Err(LineError::Busy);
        }
        if compressed && count as u64 == remaining {
            return Err(LineError::SizeOrLink);
        }
        self.offset += count as u64;
        if self.line.last() == Some(&b'\n') {
            self.line.pop();
        }
        Ok(Some(LineSpan {
            offset,
            length: count as u64,
        }))
    }

    /// Visit every physical line, including malformed JSON. Verify the source even after an early stop.
    pub fn visit(
        &mut self,
        mut visitor: impl FnMut(LineSpan, &str, Option<Value>) -> ControlFlow<()>,
    ) -> Result<(), LineError> {
        let result = (|| {
            while let Some(span) = self.next_line()? {
                let line = String::from_utf8_lossy(&self.line);
                let decoded = serde_json::from_str(&line).ok();
                if visitor(span, &line, decoded).is_break() {
                    break;
                }
            }
            Ok(())
        })();
        self.verify()?;
        result
    }

    /// Visit raw line bytes without eager JSON parsing (lets callers pre-filter lines in microseconds).
    pub(crate) fn visit_raw(
        &mut self,
        mut visitor: impl FnMut(LineSpan, &[u8]) -> ControlFlow<()>,
    ) -> Result<(), LineError> {
        let result = (|| {
            while let Some(span) = self.next_line()? {
                if visitor(span, &self.line).is_break() {
                    break;
                }
            }
            Ok(())
        })();
        self.verify()?;
        result
    }

    /// Recover one indexed row without walking or decoding earlier rows.
    pub fn read_at(&mut self, span: LineSpan) -> Result<Option<Value>, LineError> {
        self.verify()?;
        let result = self.read_indexed(span);
        self.verify()?;
        result
    }

    pub(crate) fn read_indexed(&mut self, span: LineSpan) -> Result<Option<Value>, LineError> {
        if span.length == 0
            || span
                .offset
                .checked_add(span.length)
                .is_none_or(|end| end > self.limit)
        {
            return Err(LineError::InvalidOffset);
        }
        if self.offset != span.offset {
            self.seek_to(span.offset)?;
        }
        if self.next_line()? != Some(span) {
            return Err(LineError::InvalidOffset);
        }
        Ok(serde_json::from_str(&String::from_utf8_lossy(&self.line)).ok())
    }

    fn seek_to(&mut self, target: u64) -> Result<(), LineError> {
        match &mut self.reader {
            Input::Plain(file) => {
                file.seek(SeekFrom::Start(target))?;
            }
            Input::Compressed { stream, complete } => {
                let mut offset = self.offset;
                if target < offset || target == 0 {
                    *stream = Input::decoded(self.identity.as_file(), *complete)?;
                    offset = 0;
                }
                while offset < target {
                    let data = stream.fill_buf()?;
                    if data.is_empty() {
                        return Err(LineError::InvalidOffset);
                    }
                    let count = (target - offset).min(data.len() as u64) as usize;
                    stream.consume(count);
                    offset += count as u64;
                }
            }
        }
        self.offset = target;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contains_folded_keeps_offset_coherent_for_plain_and_compressed_readers() {
        let dir = tempfile::tempdir().unwrap();
        let content = "{\"a\":\"first line alpha\"}\n{\"b\":\"second line NEEDLE_TOKEN\"}\n{\"c\":\"third line omega\"}\n";
        let plain_path = dir.path().join("sample.jsonl");
        fs::write(&plain_path, content).unwrap();

        let mut plain = JsonlReader::open(&plain_path, 1024 * 1024).unwrap();
        assert!(plain.contains_folded(&["needle_token".to_owned()], || true).unwrap());
        let first_len = content.find('\n').unwrap() as u64 + 1;
        let row0 = plain.read_at(LineSpan { offset: 0, length: first_len }).unwrap().unwrap();
        assert_eq!(row0["a"], "first line alpha");
        plain.rewind().unwrap();
        let mut lines = 0usize;
        plain.visit(|_, _, val| { if val.is_some() { lines += 1; } ControlFlow::Continue(()) }).unwrap();
        assert_eq!(lines, 3);

        let zst_path = dir.path().join("sample.jsonl.zst");
        let compressed = zstd::stream::encode_all(content.as_bytes(), 1).unwrap();
        fs::write(&zst_path, compressed).unwrap();
        let mut zreader = JsonlReader::open_compressed(&zst_path, 1024 * 1024).unwrap();
        assert!(zreader.contains_folded(&["needle_token".to_owned()], || true).unwrap());
        let zrow0 = zreader.read_at(LineSpan { offset: 0, length: first_len }).unwrap().unwrap();
        assert_eq!(zrow0["a"], "first line alpha");
        zreader.rewind().unwrap();
        let mut zlines = 0usize;
        zreader.visit(|_, _, val| { if val.is_some() { zlines += 1; } ControlFlow::Continue(()) }).unwrap();
        assert_eq!(zlines, 3);
    }
}
