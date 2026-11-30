//! Leaf transcript model types and filesystem helpers shared across transcript submodules.
//!
//! Having `ReaderError`, `TranscriptControl`, `Format`, `Decode`, and pure path/stamp helpers
//! in a leaf module eliminates the circular dependency between `transcript`, `transcript_sources`,
//! `transcript_database`, `transcript_documents`, `transcript_events`, and `transcript_plan`.

use crate::{
    policy::{self, Audit},
    transcript_continuation,
    transcript_lines::{LineError, SourceEpoch},
    transcript_tasks::{ReadBudget, TranscriptUnreadable},
};
use sha2::{Digest, Sha256};
use std::{
    fmt, io,
    path::{Path, PathBuf},
};

pub const MAX_FILE: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReaderError {
    NotFound,
    Unsupported,
    Unreadable,
    Changed,
    TooLarge,
    InvalidPart,
    InvalidSearch,
}

impl fmt::Display for ReaderError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::NotFound => "TRANSCRIPT_NOT_FOUND",
            Self::Unsupported => "TRANSCRIPT_UNSUPPORTED",
            Self::Unreadable => "TRANSCRIPT_UNREADABLE",
            Self::Changed => "TRANSCRIPT_CHANGED",
            Self::TooLarge => "TRANSCRIPT_TOO_LARGE",
            Self::InvalidPart => "TRANSCRIPT_PART_INVALID",
            Self::InvalidSearch => "TRANSCRIPT_SEARCH_INVALID",
        })
    }
}

impl std::error::Error for ReaderError {}

impl From<LineError> for ReaderError {
    fn from(error: LineError) -> Self {
        match error {
            LineError::Busy => Self::Changed,
            LineError::Io(error) if error.kind() == io::ErrorKind::NotFound => Self::NotFound,
            _ => Self::Unreadable,
        }
    }
}

impl From<TranscriptUnreadable> for ReaderError {
    fn from(_: TranscriptUnreadable) -> Self {
        Self::Unreadable
    }
}

impl From<transcript_continuation::InvalidTranscriptPart> for ReaderError {
    fn from(_: transcript_continuation::InvalidTranscriptPart) -> Self {
        Self::InvalidPart
    }
}

#[derive(Default)]
pub struct TranscriptControl<'a> {
    budget: Option<&'a ReadBudget>,
}

impl<'a> TranscriptControl<'a> {
    pub fn with_budget(budget: &'a ReadBudget) -> Self {
        Self {
            budget: Some(budget),
        }
    }

    pub(crate) fn check(&self) -> Result<(), ReaderError> {
        if let Some(budget) = self.budget {
            budget.check()?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Codex,
    Claude,
    Copilot,
    WorkBuddy,
    Cursor,
    OpenCode,
    MiMo,
    ZCode,
    Kilo,
    Cline,
    Continue,
    Gemini,
    Pi,
    Qwen,
    DeepSeek,
    Kimi,
    Antigravity,
    Qoder,
}

impl Format {
    pub fn parse(agent: &str) -> Result<Self, ReaderError> {
        match agent {
            "codex" => Ok(Self::Codex),
            "claude" => Ok(Self::Claude),
            "copilot" => Ok(Self::Copilot),
            "workbuddy" => Ok(Self::WorkBuddy),
            "cursor" => Ok(Self::Cursor),
            "opencode" => Ok(Self::OpenCode),
            "mimo" => Ok(Self::MiMo),
            "zcode" => Ok(Self::ZCode),
            "kilo" => Ok(Self::Kilo),
            "cline" => Ok(Self::Cline),
            "continue" => Ok(Self::Continue),
            "gemini" => Ok(Self::Gemini),
            "pi" => Ok(Self::Pi),
            "qwen" => Ok(Self::Qwen),
            "deepseek" => Ok(Self::DeepSeek),
            "kimi" => Ok(Self::Kimi),
            "antigravity" => Ok(Self::Antigravity),
            "qoder" => Ok(Self::Qoder),
            _ => Err(ReaderError::Unsupported),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Copilot => "copilot",
            Self::WorkBuddy => "workbuddy",
            Self::Cursor => "cursor",
            Self::OpenCode => "opencode",
            Self::MiMo => "mimo",
            Self::ZCode => "zcode",
            Self::Kilo => "kilo",
            Self::Cline => "cline",
            Self::Continue => "continue",
            Self::Gemini => "gemini",
            Self::Pi => "pi",
            Self::Qwen => "qwen",
            Self::DeepSeek => "deepseek",
            Self::Kimi => "kimi",
            Self::Antigravity => "antigravity",
            Self::Qoder => "qoder",
        }
    }

    fn listing_rule(self) -> &'static str {
        match self {
            Self::Cursor => "transcript:cursor",
            Self::Cline => "transcript:cline",
            Self::Kilo => "transcript:kilo",
            Self::Continue => "transcript:continue",
            other => other.name(),
        }
    }

    pub(crate) fn file_id(self, file: &Path) -> Option<&str> {
        let stem = path_name(file);
        match self {
            Self::Codex => uuid_suffix(stem),
            Self::Copilot | Self::Cline | Self::Kilo => file.parent()?.file_name()?.to_str(),
            Self::Claude
            | Self::Cursor
            | Self::WorkBuddy
            | Self::Continue
            | Self::Qwen
            | Self::Qoder => (!stem.is_empty()).then_some(stem),
            Self::Pi => stem.rsplit('_').next().filter(|id| !id.is_empty()),
            Self::DeepSeek => file.parent()?.file_name()?.to_str(),
            Self::Kimi => {
                let parent = file.parent()?;
                if parent.parent()?.file_name()? == "agents" {
                    parent.parent()?.parent()?.file_name()?.to_str()
                } else {
                    parent.file_name()?.to_str()
                }
            }
            Self::Antigravity => file.ancestors().nth(3)?.file_name()?.to_str(),
            Self::Gemini | Self::OpenCode | Self::MiMo | Self::ZCode => None,
        }
    }

    pub fn database(self) -> bool {
        matches!(self, Self::OpenCode | Self::MiMo | Self::ZCode | Self::Kilo)
    }

    fn permitted_file(self, file: &Path) -> bool {
        if matches!(self, Self::Codex | Self::Claude) {
            return jsonl_file_name(file);
        }
        file.extension().is_some_and(|extension| match self {
            Self::Cline | Self::Kilo | Self::Continue => extension == "json",
            Self::Gemini => extension == "json" || extension == "jsonl",
            Self::DeepSeek => extension == "jsonl" || extension == "zstd",
            Self::OpenCode | Self::MiMo | Self::ZCode => false,
            _ => extension == "jsonl",
        })
    }

    pub(crate) fn list(self, root: &str) -> Vec<PathBuf> {
        if self == Self::Continue {
            let path = Path::new(root);
            let Some(parent) = path.parent().and_then(Path::parent) else {
                return Vec::new();
            };
            return placed_subagents(parent, &["sessions"], self.listing_rule());
        }
        list(self.listing_rule(), root)
            .into_iter()
            .filter(|file| self.permitted_file(file))
            .collect()
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Decode {
    Codex { events: bool },
    Claude { embedded: bool },
    Qoder { embedded: bool },
    Copilot,
    WorkBuddy,
    Cursor,
    OpenFamily(Format),
    Cline(Format),
    Continue,
    Gemini,
    Pi,
    Qwen,
    DeepSeek,
    Kimi,
    Antigravity,
}

pub(crate) fn jsonl_file_name(file: &Path) -> bool {
    file.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name.ends_with(".jsonl") || name.ends_with(".jsonl.zst") || name.ends_with(".jsonl.zstd")
        })
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

pub(crate) fn path_name(file: &Path) -> &str {
    let name = file
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    name.strip_suffix(".jsonl.zstd")
        .or_else(|| name.strip_suffix(".jsonl.zst"))
        .or_else(|| name.strip_suffix(".jsonl"))
        .unwrap_or_else(|| file.file_stem().and_then(|n| n.to_str()).unwrap_or_default())
}

fn uuid_suffix(name: &str) -> Option<&str> {
    let suffix = name.get(name.len().checked_sub(36)?..)?;
    suffix
        .bytes()
        .enumerate()
        .all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
        .then_some(suffix)
}

pub(crate) fn list(agent: &str, root: &str) -> Vec<PathBuf> {
    policy::files_under(agent, root, &mut Audit::new(), None).map_or_else(
        |_| Vec::new(),
        |result| result.files.into_iter().map(PathBuf::from).collect(),
    )
}

pub(crate) fn placed_directory(parent: &Path, middle: &[&str]) -> Option<PathBuf> {
    let directory = middle
        .iter()
        .fold(parent.to_owned(), |path, name| path.join(name));
    let expected = parent
        .canonicalize()
        .ok()
        .map(|root| middle.iter().fold(root, |path, name| path.join(name)));
    if expected.is_none() || directory.canonicalize().ok() != expected {
        return None;
    }
    Some(directory)
}

pub(crate) fn placed_subagents(parent: &Path, middle: &[&str], rule: &str) -> Vec<PathBuf> {
    placed_directory(parent, middle)
        .as_deref()
        .and_then(Path::to_str)
        .map(|root| list(rule, root))
        .unwrap_or_default()
}

pub(crate) fn stamp_of(epochs: impl IntoIterator<Item = Option<SourceEpoch>>) -> String {
    let stamp = epochs
        .into_iter()
        .map(|epoch| {
            epoch.map_or_else(
                || "-".to_owned(),
                |epoch| format!("{}:{}", epoch.length, epoch.rounded_ms()),
            )
        })
        .collect::<Vec<_>>()
        .join("|");
    if stamp.len() > 64 {
        format!("{:x}", Sha256::digest(stamp.as_bytes()))
    } else {
        stamp
    }
}
