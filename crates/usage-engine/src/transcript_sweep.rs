use super::{
    units, utf16_slice, Body, IndexedText, Matcher, ReaderError, Replay, Session, TranscriptControl,
};
use crate::{
    js_json,
    sessions::js_trim,
    transcript_sources::{file_index, valid_id, Format, Sources},
};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    collections::HashMap,
    ops::ControlFlow,
    path::PathBuf,
    time::{Duration, Instant},
};

pub const DEFAULT_BUDGET: Duration = Duration::from_secs(6);
const SNIPPETS: usize = 3;
const BEFORE: usize = 36;
const AFTER: usize = 72;

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub key: String,
    pub agent: String,
    pub id: String,
    pub cwd: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTarget {
    pub path: String,
    pub cwd: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Batch<ResultRow> {
    pub results: Vec<ResultRow>,
    pub scanned: usize,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub key: String,
    pub hits: usize,
    pub snippets: Vec<Snippet>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snippet {
    pub kind: String,
    pub before: String,
    pub r#match: String,
    pub after: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileHit {
    pub key: String,
    pub exact: bool,
    pub path: String,
    pub added: usize,
    pub removed: usize,
    pub calls: usize,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileProvenanceHit {
    pub path: String,
    pub session_key: String,
    pub agent: String,
    pub session_id: String,
    pub turn_number: usize,
    pub item_index: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    pub tool_name: String,
    pub added: usize,
    pub removed: usize,
    pub calls: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_snippet: Option<String>,
    pub matched_path: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolHit {
    pub key: String,
    pub mcp: Map<String, Value>,
    pub skill: Map<String, Value>,
}

pub(crate) fn allowed_text(text: &str, max: usize) -> bool {
    !js_trim(text).is_empty()
        && units(text) <= max
        && !text.bytes().any(|byte| byte < 32 || byte == 127)
}

fn forms(needle: &str) -> Vec<String> {
    use std::fmt::Write;
    let quoted = js_json::stringify(&json!(needle));
    let escaped = quoted[1..quoted.len() - 1].to_lowercase();
    let mut ascii = String::new();
    for unit in escaped.encode_utf16() {
        if (0x20..=0x7e).contains(&unit) {
            ascii.push(char::from(unit as u8));
        } else {
            let _ = write!(ascii, "\\u{unit:04x}");
        }
    }
    let mut forms = vec![needle.to_owned()];
    for other in [escaped, ascii] {
        if !forms.contains(&other) {
            forms.push(other);
        }
    }
    forms
}

struct Scan<'a, 'b> {
    roots: &'a Value,
    prefilter: &'a [String],
    codex_event_fallback: bool,
    budget: Duration,
    control: &'a TranscriptControl<'b>,
}

impl Scan<'_, '_> {
    fn run<Row: Send>(
        &self,
        entries: &[Entry],
        visit: impl Fn(&Entry, Session) -> Result<Option<Row>, ReaderError> + Sync,
    ) -> Result<Batch<Row>, ReaderError> {
        use std::sync::Mutex;
        let started = Instant::now();
        let mut results = Vec::new();
        let mut scanned = 0;
        let mut roots_by_format = HashMap::<Format, Vec<String>>::new();
        let mut indexes = HashMap::<Format, HashMap<String, PathBuf>>::new();
        let mut database_batches = HashMap::<Format, HashMap<usize, Option<Row>>>::new();

        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(2, 6);

        let mut pos = 0;
        while pos < entries.len() {
            self.control.check()?;
            if scanned > 0 && started.elapsed() >= self.budget {
                break;
            }
            // Collect a contiguous run of file-backed entries; stop on a database-backed entry or
            // budget expiration so SQLite batches and pagination (`entries[scanned..]`) stay exact.
            let mut file_run: Vec<(usize, &Entry, Format, PathBuf)> = Vec::new();
            let mut run_trailing_skips: Vec<usize> = Vec::new();
            let mut db_item: Option<(usize, Format)> = None;
            let mut run_skipped_before = 0usize;
            while pos < entries.len() {
                self.control.check()?;
                if (scanned > 0 || !file_run.is_empty()) && started.elapsed() >= self.budget {
                    break;
                }
                let position = pos;
                let entry = &entries[position];
                let Ok(format) = Format::parse(&entry.agent) else {
                    pos += 1;
                    if let Some(last) = run_trailing_skips.last_mut() {
                        *last += 1;
                    } else {
                        run_skipped_before += 1;
                    }
                    continue;
                };
                if !valid_id(&entry.id) {
                    pos += 1;
                    if let Some(last) = run_trailing_skips.last_mut() {
                        *last += 1;
                    } else {
                        run_skipped_before += 1;
                    }
                    continue;
                }
                let roots = roots_by_format.entry(format).or_insert_with(|| {
                    self.roots[format.name()]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                });
                let index = match indexes.entry(format) {
                    std::collections::hash_map::Entry::Occupied(index) => index.into_mut(),
                    std::collections::hash_map::Entry::Vacant(slot) => {
                        slot.insert(file_index(format, roots, self.control)?)
                    }
                };
                if let Some(file) = index.get(&entry.id) {
                    pos += 1;
                    file_run.push((position, entry, format, file.to_owned()));
                    run_trailing_skips.push(0);
                    if self.budget <= Duration::from_millis(5) && scanned == 0 && file_run.len() == 1 {
                        break;
                    }
                } else if format.database() {
                    if !file_run.is_empty() {
                        break;
                    }
                    pos += 1;
                    db_item = Some((position, format));
                    break;
                } else {
                    pos += 1;
                    if let Some(last) = run_trailing_skips.last_mut() {
                        *last += 1;
                    } else {
                        run_skipped_before += 1;
                    }
                }
            }
            scanned += run_skipped_before;

            if !file_run.is_empty() {
                if file_run.len() == 1 || self.budget <= Duration::from_millis(5) {
                    for (idx, (_, entry, format, ref file)) in file_run.iter().enumerate() {
                        self.control.check()?;
                        if (scanned > 0 || idx > 0) && started.elapsed() >= self.budget {
                            break;
                        }
                        let row = (|| {
                            let sources = Sources::from_listed(
                                *format,
                                file.to_owned(),
                                &entry.id,
                                false,
                                self.control,
                            )?;
                            let session = Session::index(
                                sources,
                                self.codex_event_fallback,
                                Some(self.prefilter),
                                self.control,
                            )?;
                            match session {
                                Some(session) => visit(entry, session),
                                None => Ok(None),
                            }
                        })();
                        self.control.check()?;
                        scanned += 1 + run_trailing_skips[idx];
                        if let Ok(Some(row)) = row {
                            results.push(row);
                        }
                    }
                } else {
                    // Single persistent thread pool across the contiguous file run: zero per-wave
                    // thread churn, strict budget gating before each claim, and contiguous `scanned`.
                    let run_workers = workers.min(file_run.len());
                    let next_idx = Mutex::new(0usize);
                    let slots: Vec<Mutex<Option<Result<Option<Row>, ReaderError>>>> =
                        (0..file_run.len()).map(|_| Mutex::new(None)).collect();
                    let base_scanned = scanned;
                    std::thread::scope(|scope| {
                        for _ in 0..run_workers {
                            let next_idx = &next_idx;
                            let slots = &slots;
                            let file_run = &file_run;
                            let visit = &visit;
                            let control = self.control;
                            let prefilter = self.prefilter;
                            let codex_event_fallback = self.codex_event_fallback;
                            let budget = self.budget;
                            scope.spawn(move || loop {
                                let idx = {
                                    let Ok(mut guard) = next_idx.lock() else {
                                        break;
                                    };
                                    if *guard >= file_run.len()
                                        || control.check().is_err()
                                        || ((base_scanned > 0 || *guard > 0)
                                            && started.elapsed() >= budget)
                                    {
                                        break;
                                    }
                                    let claimed = *guard;
                                    *guard += 1;
                                    claimed
                                };
                                let (_, entry, format, ref file) = file_run[idx];
                                let row = (|| {
                                    let sources = Sources::from_listed(
                                        format,
                                        file.to_owned(),
                                        &entry.id,
                                        false,
                                        control,
                                    )?;
                                    let session = Session::index(
                                        sources,
                                        codex_event_fallback,
                                        Some(prefilter),
                                        control,
                                    )?;
                                    match session {
                                        Some(session) => visit(entry, session),
                                        None => Ok(None),
                                    }
                                })();
                                if let Ok(mut slot) = slots[idx].lock() {
                                    *slot = Some(row);
                                }
                            });
                        }
                    });
                    self.control.check()?;
                    let claimed_count = next_idx.into_inner().unwrap_or(0).min(file_run.len());
                    for (idx, slot) in slots.into_iter().take(claimed_count).enumerate() {
                        scanned += 1 + run_trailing_skips[idx];
                        if let Ok(Some(Ok(Some(row)))) = slot.into_inner() {
                            results.push(row);
                        }
                    }
                    if claimed_count < file_run.len() {
                        break;
                    }
                }
            }

            if let Some((position, format)) = db_item {
                scanned += 1;
                let roots = &roots_by_format[&format];
                let index = &indexes[&format];
                let batch = match database_batches.entry(format) {
                    std::collections::hash_map::Entry::Occupied(batch) => batch.into_mut(),
                    std::collections::hash_map::Entry::Vacant(slot) => {
                        let selected: Vec<_> = entries
                            .iter()
                            .enumerate()
                            .skip(position)
                            .filter(|(_, entry)| {
                                entry.agent == format.name()
                                    && valid_id(&entry.id)
                                    && !index.contains_key(&entry.id)
                            })
                            .map(|(position, entry)| (position, entry.id.as_str()))
                            .collect();
                        let found = crate::transcript_database::scan_databases(
                            format,
                            roots,
                            &selected,
                            self.control,
                            |position, sources| {
                                let session = Session::index(sources, false, None, self.control)?
                                    .ok_or(ReaderError::Unreadable)?;
                                visit(&entries[position], session)
                            },
                        )?;
                        slot.insert(found)
                    }
                };
                if let Some(Some(row)) = batch.remove(&position) {
                    results.push(row);
                }
            }
        }
        Ok(Batch { results, scanned })
    }
}

fn first_position(text: &str, needle: &str) -> Option<usize> {
    if text.is_ascii() && needle.is_ascii() {
        let nb = needle.as_bytes();
        if nb.is_empty() {
            return Some(0);
        }
        let tb = text.as_bytes();
        if tb.len() < nb.len() {
            return None;
        }
        let first = nb[0];
        let limit = tb.len() - nb.len();
        for i in 0..=limit {
            if tb[i].to_ascii_lowercase() == first
                && tb[i..i + nb.len()]
                    .iter()
                    .zip(nb.iter())
                    .all(|(a, b)| a.to_ascii_lowercase() == *b)
            {
                return Some(i);
            }
        }
        return None;
    }
    let lower = text.to_lowercase();
    lower.find(needle).map(|index| units(&lower[..index]))
}

fn position(
    text: &IndexedText,
    replay: &mut Replay<'_, '_>,
    needle: &str,
) -> Result<Option<usize>, ReaderError> {
    let mut matcher = Matcher::new(needle);
    let mut first = None;
    let mut offset = 0;
    let width = units(needle);
    text.visit_until(replay, 0, text.length, |fragment| {
        if fragment.is_ascii() {
            for &byte in fragment.as_bytes() {
                offset += 1;
                if matcher.accept(byte.to_ascii_lowercase()) {
                    first = Some(offset - width);
                    return ControlFlow::Break(());
                }
            }
            return ControlFlow::Continue(());
        }
        let lower = fragment.to_lowercase();
        for character in lower.chars() {
            offset += character.len_utf16();
            if character
                .encode_utf8(&mut [0; 4])
                .bytes()
                .any(|byte| matcher.accept(byte))
            {
                first = Some(offset - width);
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    })?;
    Ok(first)
}

fn spaces(text: &str) -> String {
    let mut flat = String::with_capacity(text.len());
    let mut is_space = false;
    for character in text.chars() {
        if character.is_whitespace() || character == '\u{feff}' {
            if !is_space {
                flat.push(' ');
            }
            is_space = true;
        } else {
            flat.push(character);
            is_space = false;
        }
    }
    flat
}

fn snippet(
    kind: &str,
    total: usize,
    at: usize,
    width: usize,
    mut slice: impl FnMut(usize, usize) -> Result<String, ReaderError>,
) -> Result<Snippet, ReaderError> {
    let start = at.saturating_sub(BEFORE);
    let end = total.min(at + width + AFTER);
    let before = spaces(&slice(start, at)?);
    let after = spaces(&slice(at + width, end)?);
    Ok(Snippet {
        kind: kind.to_owned(),
        before: format!(
            "{}{}",
            if start > 0 { "…" } else { "" },
            before.trim_start()
        ),
        r#match: slice(at, at + width)?,
        after: format!("{}{}", after.trim_end(), if end < total { "…" } else { "" }),
    })
}

fn match_text(
    kind: &str,
    text: &IndexedText,
    replay: &mut Replay<'_, '_>,
    needle: &str,
    show_snippet: bool,
) -> Result<(bool, Option<Snippet>), ReaderError> {
    let Some(at) = position(text, replay, needle)? else {
        return Ok((false, None));
    };
    let found = show_snippet
        .then(|| {
            snippet(kind, text.length, at, units(needle), |start, end| {
                text.range(replay, start, end)
            })
        })
        .transpose()?;
    Ok((true, found))
}

fn match_literal(
    kind: &str,
    text: &str,
    needle: &str,
    show_snippet: bool,
) -> Result<(bool, Option<Snippet>), ReaderError> {
    let Some(at) = first_position(text, needle) else {
        return Ok((false, None));
    };
    let found = show_snippet
        .then(|| {
            snippet(kind, units(text), at, units(needle), |start, end| {
                Ok(utf16_slice(text, start, end).to_owned())
            })
        })
        .transpose()?;
    Ok((true, found))
}

fn search_session(
    entry: &Entry,
    session: Session,
    needle: &str,
    control: &TranscriptControl<'_>,
) -> Result<Option<SearchHit>, ReaderError> {
    let mut replay = Replay::new(&session.sources, control);
    let mut hits = 0;
    let mut snippets = Vec::new();
    for item in &session.items {
        control.check()?;
        let show_snippet = snippets.len() < SNIPPETS;
        let (matched, snippet) = match &item.body {
            Body::Text(text) => match_text(item.kind, text, &mut replay, needle, show_snippet)?,
            Body::Tool(tool) => {
                let mut found = match_literal(item.kind, &tool.summary, needle, show_snippet)?;
                if !found.0 {
                    if let Some(output) = &tool.output {
                        found = match_text(item.kind, output, &mut replay, needle, show_snippet)?;
                    }
                }
                if !found.0 {
                    if let Some((pointer, _, _)) = &tool.change {
                        found = match_literal(
                            item.kind,
                            &replay.change(*pointer)?.diff,
                            needle,
                            show_snippet,
                        )?;
                    }
                }
                found
            }
            Body::Image { .. } => (false, None),
        };
        hits += usize::from(matched);
        snippets.extend(snippet);
    }
    replay.finish()?;
    Ok((hits > 0).then(|| SearchHit {
        key: entry.key.to_owned(),
        hits,
        snippets,
    }))
}

/// Search saved entries in the supplied order. At least the first entry is attempted even on an expired sweep budget.
pub fn search(
    entries: &[Entry],
    roots: &Value,
    query: &str,
    budget: Duration,
    control: &TranscriptControl<'_>,
) -> Result<Batch<SearchHit>, ReaderError> {
    let query = js_trim(query);
    if !allowed_text(query, 120) {
        return Err(ReaderError::InvalidSearch);
    }
    let needle = query.to_lowercase();
    Scan {
        roots,
        prefilter: &forms(&needle),
        codex_event_fallback: true,
        budget,
        control,
    }
    .run(entries, |entry, session| {
        search_session(entry, session, &needle, control)
    })
}

fn slashes(value: &str) -> String {
    let mut text = String::with_capacity(value.len());
    let mut slash = false;
    for character in value.chars() {
        if matches!(character, '\\' | '/') {
            if !slash {
                text.push('/');
            }
            slash = true;
        } else {
            text.push(character);
            slash = false;
        }
    }
    text.strip_prefix("./").unwrap_or(&text).to_lowercase()
}

struct Placed {
    absolute: Option<String>,
    relative: Option<String>,
}

fn placed(file: &str, cwd: Option<&str>) -> Placed {
    let name = slashes(file);
    let root = cwd.filter(|cwd| !cwd.is_empty()).map(slashes);
    let base = root
        .as_deref()
        .map(|root| root.strip_suffix('/').unwrap_or(root));
    let rooted = name.starts_with('/')
        || matches!(name.as_bytes(), [drive, b':', b'/', ..] if drive.is_ascii_lowercase());
    if rooted {
        let relative = base
            .and_then(|base| name.strip_prefix(base)?.strip_prefix('/'))
            .map(str::to_owned);
        Placed {
            absolute: Some(name),
            relative,
        }
    } else {
        Placed {
            absolute: base.map(|base| format!("{base}/{name}")),
            relative: Some(name),
        }
    }
}

fn history_session(entry: &Entry, session: Session, target: &Placed) -> Option<FileHit> {
    let mut result: Option<FileHit> = None;
    for item in session.items {
        let Body::Tool(tool) = item.body else {
            continue;
        };
        if tool.failed {
            continue;
        }
        let Some((_, changes, _)) = tool.change else {
            continue;
        };
        for changed in changes {
            let actual = placed(&changed.path, entry.cwd.as_deref());
            let exact = target.absolute.as_ref().is_some_and(|target| {
                !target.is_empty() && actual.absolute.as_ref() == Some(target)
            });
            let relative = target.relative.as_ref().is_some_and(|target| {
                target.contains('/') && actual.relative.as_ref() == Some(target)
            });
            if exact || relative {
                let hit = result.get_or_insert_with(|| FileHit {
                    key: entry.key.to_owned(),
                    exact: false,
                    path: changed.path,
                    added: 0,
                    removed: 0,
                    calls: 0,
                });
                hit.exact |= exact;
                hit.added += changed.added;
                hit.removed += changed.removed;
                hit.calls += 1;
            }
        }
    }
    result
}

/// Compare edit paths as recorded; never resolve or open a path supplied by a transcript tool.
pub fn file_history(
    entries: &[Entry],
    roots: &Value,
    target: &FileTarget,
    budget: Duration,
    control: &TranscriptControl<'_>,
) -> Result<Batch<FileHit>, ReaderError> {
    if !allowed_text(&target.path, 1000) {
        return Err(ReaderError::InvalidSearch);
    }
    let wanted = placed(&target.path, target.cwd.as_deref());
    let slash = slashes(&target.path);
    let base = slash.rsplit('/').next().unwrap_or_default();
    Scan {
        roots,
        prefilter: &forms(base),
        codex_event_fallback: false,
        budget,
        control,
    }
    .run(entries, |entry, session| {
        Ok(history_session(entry, session, &wanted))
    })
}

fn clean_prompt_snippet(raw: &str) -> Option<String> {
    let mut cleaned = raw.trim().to_owned();
    for _ in 0..4 {
        let trimmed = cleaned.trim_start();
        if !trimmed.starts_with('<') {
            break;
        }
        let Some(gt) = trimmed.find('>') else {
            break;
        };
        let tag_inner = &trimmed[1..gt];
        let tag_name = tag_inner
            .trim_start_matches('/')
            .split_whitespace()
            .next()
            .unwrap_or("");
        if tag_name.is_empty()
            || !tag_name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':'))
        {
            break;
        }
        if !tag_inner.starts_with('/') {
            let close_tag = format!("</{tag_name}>");
            if let Some(close_pos) = trimmed[gt + 1..].find(&close_tag) {
                let after = trimmed[gt + 1 + close_pos + close_tag.len()..].trim();
                if !after.is_empty() {
                    cleaned = after.to_owned();
                } else {
                    cleaned = trimmed[gt + 1..gt + 1 + close_pos].trim().to_owned();
                }
                continue;
            }
        }
        cleaned = trimmed[gt + 1..].trim().to_owned();
    }
    let source = if cleaned.is_empty() { raw } else { cleaned.as_str() };
    let line = source.lines().map(str::trim).find(|l| !l.is_empty())?;
    let no_heading = line.trim_start_matches('#').trim();
    let flat = spaces(no_heading);
    let trimmed = flat.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut out: String = trimmed.chars().take(100).collect();
    if trimmed.chars().count() > 100 {
        out.push('…');
    }
    Some(out)
}

fn is_user_question_item(item: &super::Item) -> bool {
    if item.side.is_some() {
        return false;
    }
    item.kind == "user" || matches!(item.body, Body::Image { from: "user", .. })
}

fn provenance_session(
    entry: &Entry,
    session: Session,
    targets: &[(String, Placed)],
    control: &TranscriptControl<'_>,
) -> Result<Option<Vec<FileProvenanceHit>>, ReaderError> {
    let mut replay = Replay::new(&session.sources, control);
    let mut current_turn: usize = 0;
    let mut has_body = false;
    let mut turn_has_question = false;
    let mut turn_user_idx: Option<usize> = None;
    let mut turn_snippet_cache: HashMap<usize, Option<String>> = HashMap::new();
    let mut by_path: IndexMap<String, FileProvenanceHit> = IndexMap::new();

    for (item_index, item) in session.items.iter().enumerate() {
        control.check()?;
        if is_user_question_item(item) {
            if has_body {
                has_body = false;
                turn_has_question = false;
                turn_user_idx = None;
            }
            if !turn_has_question {
                current_turn += 1;
                turn_has_question = true;
            }
            if turn_user_idx.is_none() && item.kind == "user" {
                turn_user_idx = Some(item_index);
            }
            continue;
        }
        has_body = true;

        let Body::Tool(tool) = &item.body else {
            continue;
        };
        if tool.failed {
            continue;
        }
        let Some((_, changes, _)) = &tool.change else {
            continue;
        };

        for changed in changes {
            let actual = placed(&changed.path, entry.cwd.as_deref());
            for (rel_path, target) in targets {
                let exact = target.absolute.as_ref().is_some_and(|t| {
                    !t.is_empty() && actual.absolute.as_ref() == Some(t)
                });
                let relative = target.relative.as_ref().is_some_and(|t| {
                    !t.is_empty() && actual.relative.as_ref() == Some(t)
                });
                if !exact && !relative {
                    continue;
                }

                let prompt_snippet = if let Some(uidx) = turn_user_idx {
                    if let Some(cached) = turn_snippet_cache.get(&uidx) {
                        cached.clone()
                    } else {
                        let computed = match &session.items[uidx].body {
                            Body::Text(text) => {
                                let max_len = text.length.min(480);
                                text.range(&mut replay, 0, max_len)
                                    .ok()
                                    .and_then(|s| clean_prompt_snippet(&s))
                            }
                            _ => None,
                        };
                        turn_snippet_cache.insert(uidx, computed.clone());
                        computed
                    }
                } else {
                    None
                };

                let key = rel_path.to_ascii_lowercase();
                match by_path.get_mut(&key) {
                    Some(existing) => {
                        existing.calls += 1;
                        existing.added += changed.added;
                        existing.removed += changed.removed;
                        // Keep the latest step in this session so jump lands on the final edit.
                        existing.turn_number = current_turn;
                        existing.item_index = item_index;
                        if item.at.is_some() {
                            existing.at = item.at.clone();
                        }
                        existing.tool_name = tool.name.clone();
                        existing.matched_path = changed.path.clone();
                        if prompt_snippet.is_some() {
                            existing.prompt_snippet = prompt_snippet;
                        }
                    }
                    None => {
                        by_path.insert(
                            key,
                            FileProvenanceHit {
                                path: rel_path.clone(),
                                session_key: entry.key.clone(),
                                agent: entry.agent.clone(),
                                session_id: entry.id.clone(),
                                turn_number: current_turn,
                                item_index,
                                at: item.at.clone(),
                                tool_name: tool.name.clone(),
                                added: changed.added,
                                removed: changed.removed,
                                calls: 1,
                                prompt_snippet,
                                matched_path: changed.path.clone(),
                            },
                        );
                    }
                }
            }
        }
    }
    replay.finish()?;
    if by_path.is_empty() {
        Ok(None)
    } else {
        Ok(Some(by_path.into_values().collect()))
    }
}

/// Scans project-scoped sessions newest-first to trace which Agent session, turn, and step
/// modified any of `rel_paths` inside `worktree_cwd`.
pub fn file_provenance(
    entries: &[Entry],
    roots: &Value,
    worktree_cwd: &str,
    rel_paths: &[String],
    budget: Duration,
    control: &TranscriptControl<'_>,
) -> Result<Batch<FileProvenanceHit>, ReaderError> {
    let mut targets: Vec<(String, Placed)> = Vec::new();
    let mut prefilter: Vec<String> = Vec::new();
    for raw in rel_paths.iter().take(40) {
        let trimmed = raw.trim();
        if trimmed.is_empty() || !allowed_text(trimmed, 1000) {
            continue;
        }
        let target = placed(trimmed, Some(worktree_cwd));
        let slash = slashes(trimmed);
        let base = slash.rsplit('/').next().unwrap_or_default();
        if !base.is_empty() {
            for form in forms(base) {
                if !prefilter.contains(&form) {
                    prefilter.push(form);
                }
            }
        }
        targets.push((trimmed.replace('\\', "/"), target));
    }
    if targets.is_empty() || entries.is_empty() {
        return Ok(Batch {
            results: Vec::new(),
            scanned: 0,
        });
    }

    let batch = Scan {
        roots,
        prefilter: &prefilter,
        codex_event_fallback: false,
        budget,
        control,
    }
    .run(entries, |entry, session| {
        provenance_session(entry, session, &targets, control)
    })?;

    let mut flattened = Vec::new();
    for group in batch.results {
        flattened.extend(group);
    }
    Ok(Batch {
        results: flattened,
        scanned: batch.scanned,
    })
}

pub fn tool_use(
    entries: &[Entry],
    roots: &Value,
    budget: Duration,
    control: &TranscriptControl<'_>,
) -> Result<Batch<ToolHit>, ReaderError> {
    use std::sync::LazyLock;
    static SKILL: LazyLock<Option<regex::Regex>> =
        LazyLock::new(|| regex::Regex::new(r#""skill"\s*:\s*"([^"]{1,120})""#).ok());
    Scan {
        roots,
        prefilter: &["mcp__".to_owned(), "\"skill\"".to_owned()],
        codex_event_fallback: false,
        budget,
        control,
    }
    .run(entries, |entry, session| {
        let mut mcp = IndexMap::<String, usize>::new();
        let mut skill = IndexMap::<String, usize>::new();
        for item in session.items {
            control.check()?;
            let Body::Tool(tool) = item.body else {
                continue;
            };
            if let Some((server, _)) = tool
                .name
                .strip_prefix("mcp__")
                .and_then(|name| name.split_once("__"))
                .filter(|(name, _)| !name.is_empty())
            {
                *mcp.entry(server.to_owned()).or_default() += 1;
            }
            if tool.name == "Skill" {
                if let Some(used) = SKILL
                    .as_ref()
                    .and_then(|pattern| pattern.captures(&tool.summary))
                    .and_then(|capture| capture.get(1))
                {
                    if units(used.as_str()) <= 120 {
                        *skill.entry(used.as_str().to_owned()).or_default() += 1;
                    }
                }
            }
        }
        let encode = |counts: IndexMap<String, usize>| {
            counts
                .into_iter()
                .map(|(name, count)| (name, json!(count)))
                .collect()
        };
        Ok((!mcp.is_empty() || !skill.is_empty()).then(|| ToolHit {
            key: entry.key.to_owned(),
            mcp: encode(mcp),
            skill: encode(skill),
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_prompt_snippet_strips_wrapper_tags_and_markdown_headings() {
        assert_eq!(
            clean_prompt_snippet("<USER_REQUEST>\n# 优化质量门禁页\n补充详细内容\n</USER_REQUEST>").as_deref(),
            Some("优化质量门禁页")
        );
        assert_eq!(
            clean_prompt_snippet("<system-reminder>ignored</system-reminder>\n修复 AGENTS.md 校验").as_deref(),
            Some("修复 AGENTS.md 校验")
        );
    }

    #[test]
    fn file_provenance_traces_exact_turn_timestamp_and_prompt() {
        let tmp = tempfile::tempdir().unwrap();
        let claude_root = tmp.path().join("claude-projects");
        let project_dir = claude_root.join("demo-proj");
        std::fs::create_dir_all(&project_dir).unwrap();
        let worktree = tmp.path().join("work1");
        std::fs::create_dir_all(&worktree).unwrap();
        let wt_str = worktree.to_string_lossy().replace('\\', "/");
        let target_abs = format!("{wt_str}/AGENTS.md");

        let session_id = "11111111-2222-3333-4444-555555555555";
        let jsonl_path = project_dir.join(format!("{session_id}.jsonl"));
        let rows = [
            json!({
                "type": "user",
                "timestamp": "2026-12-10T10:00:00Z",
                "message": { "role": "user", "content": "先检查项目目录结构" }
            }),
            json!({
                "type": "assistant",
                "timestamp": "2026-12-10T10:00:10Z",
                "message": { "role": "assistant", "content": [{ "type": "text", "text": "已查看完毕。" }] }
            }),
            json!({
                "type": "user",
                "timestamp": "2026-12-10T10:05:00Z",
                "message": { "role": "user", "content": "帮我更新 AGENTS.md 里的打包规范" }
            }),
            json!({
                "type": "assistant",
                "timestamp": "2026-12-10T10:05:22Z",
                "message": {
                    "role": "assistant",
                    "content": [{
                        "type": "tool_use",
                        "id": "call_1",
                        "name": "Edit",
                        "input": {
                            "file_path": target_abs,
                            "old_string": "old rule",
                            "new_string": "new rule\nextra line"
                        }
                    }]
                }
            }),
            json!({
                "type": "user",
                "timestamp": "2026-12-10T10:05:23Z",
                "message": {
                    "role": "user",
                    "content": [{
                        "type": "tool_result",
                        "tool_use_id": "call_1",
                        "content": "File updated"
                    }]
                }
            }),
        ];
        let body = rows.iter().map(|v| v.to_string()).collect::<Vec<_>>().join("\n") + "\n";
        std::fs::write(&jsonl_path, body).unwrap();

        let entries = vec![Entry {
            key: "a".repeat(64),
            agent: "claude".to_owned(),
            id: session_id.to_owned(),
            cwd: Some(wt_str.clone()),
        }];
        let roots = json!({
            "claude": [claude_root.to_string_lossy().to_string()]
        });
        let control = TranscriptControl::default();
        let batch = file_provenance(
            &entries,
            &roots,
            &wt_str,
            &["AGENTS.md".to_owned()],
            Duration::from_secs(5),
            &control,
        )
        .unwrap();
        assert_eq!(batch.results.len(), 1);
        let hit = &batch.results[0];
        assert_eq!(hit.path, "AGENTS.md");
        assert_eq!(hit.turn_number, 2);
        assert_eq!(hit.tool_name, "Edit");
        assert_eq!(hit.at.as_deref(), Some("2026-12-10T10:05:22.000Z"));
        assert_eq!(hit.prompt_snippet.as_deref(), Some("帮我更新 AGENTS.md 里的打包规范"));
        assert!(hit.added >= 1);
        assert_eq!(hit.calls, 1);
    }

    #[test]
    fn search_large_corpus_parity_and_timing() {
        let tmp = tempfile::tempdir().unwrap();
        let claude_root = tmp.path().join("claude-projects");
        let project_dir = claude_root.join("bench-proj");
        std::fs::create_dir_all(&project_dir).unwrap();

        let filler = "The rendering pipeline batches intersection observer entries across animation frames without forcing synchronous style recalculation or layout thrashing in the viewport container. ".repeat(3);
        let mut entries = Vec::with_capacity(120);
        for i in 0..120usize {
            let sid = format!("{i:08x}-2222-3333-4444-555555555555");
            let path = project_dir.join(format!("{sid}.jsonl"));
            let mut body = String::with_capacity(180_000);
            for line_no in 0..220usize {
                let marker = if (i == 17 || i == 63 || i == 109) && line_no == 140 {
                    " NEEDLE_QUARTZ_987654 found in hot path "
                } else {
                    ""
                };
                let role = if line_no % 2 == 0 { "user" } else { "assistant" };
                let row = if role == "user" {
                    format!(
                        "{{\"type\":\"user\",\"timestamp\":\"2026-12-10T10:{:02}:{:02}Z\",\"message\":{{\"role\":\"user\",\"content\":\"Turn {} {} {}\"}}}}\n",
                        (line_no / 60) % 60,
                        line_no % 60,
                        line_no,
                        marker,
                        filler
                    )
                } else {
                    format!(
                        "{{\"type\":\"assistant\",\"timestamp\":\"2026-12-10T10:{:02}:{:02}Z\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"Reply {} {} {}\"}}]}}}}\n",
                        (line_no / 60) % 60,
                        line_no % 60,
                        line_no,
                        marker,
                        filler
                    )
                };
                body.push_str(&row);
            }
            std::fs::write(&path, body).unwrap();
            entries.push(Entry {
                key: format!("{i:064x}"),
                agent: "claude".to_owned(),
                id: sid,
                cwd: Some("E:/bench".to_owned()),
            });
        }
        let roots = json!({
            "claude": [claude_root.to_string_lossy().to_string()]
        });
        let control = TranscriptControl::default();
        let t0 = Instant::now();
        let batch = search(
            &entries,
            &roots,
            "needle_quartz_987654",
            Duration::from_secs(30),
            &control,
        )
        .unwrap();
        let cold_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let t1 = Instant::now();
        let batch2 = search(
            &entries,
            &roots,
            "needle_quartz_987654",
            Duration::from_secs(30),
            &control,
        )
        .unwrap();
        let warm_ms = t1.elapsed().as_secs_f64() * 1000.0;
        eprintln!(
            "BENCH_SWEEP_SEARCH scanned={} hits={} cold_ms={:.2} warm_ms={:.2}",
            batch.scanned,
            batch.results.len(),
            cold_ms,
            warm_ms
        );
        assert_eq!(batch.scanned, batch2.scanned);
        assert_eq!(batch.results.len(), batch2.results.len());
        assert_eq!(batch.scanned, 120);
        let keys: Vec<&str> = batch.results.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(
            keys,
            vec![
                format!("{:064x}", 17),
                format!("{:064x}", 63),
                format!("{:064x}", 109),
            ]
        );
        for hit in &batch.results {
            assert_eq!(hit.hits, 1);
            assert_eq!(hit.snippets.len(), 1);
            assert_eq!(hit.snippets[0].r#match, "NEEDLE_QUARTZ_987654");
        }
        // Tight budget pagination must resume contiguously without dropping or duplicating hits.
        let mut cursor = 0usize;
        let mut paged_keys = Vec::new();
        while cursor < entries.len() {
            let step = search(
                &entries[cursor..],
                &roots,
                "needle_quartz_987654",
                Duration::from_millis(8),
                &control,
            )
            .unwrap();
            assert!(step.scanned > 0);
            for hit in step.results {
                paged_keys.push(hit.key);
            }
            cursor += step.scanned;
        }
        assert_eq!(cursor, entries.len());
        assert_eq!(
            paged_keys,
            vec![
                format!("{:064x}", 17),
                format!("{:064x}", 63),
                format!("{:064x}", 109),
            ]
        );
    }
}
