use crate::model::{ReportData, SessionMeta, Source, ToolEvent, Usage, UsageEvent};
use anyhow::{Context, Result};
use chrono::{DateTime, Local, NaiveDateTime};
use rusqlite::Connection;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::Duration;

const TRANSCRIPT_FILE_NAME: &str = "transcript.jsonl";

#[derive(Clone, Debug, Default)]
struct SummaryInfo {
    project: String,
    fallback_date: String,
}

#[derive(Debug, Deserialize)]
struct TranscriptRecord {
    #[serde(default)]
    step_index: Option<u64>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    input_tokens: u64,
    #[serde(default, alias = "cached_input_tokens")]
    cache_read_tokens: u64,
    #[serde(
        default,
        alias = "cache_creation_tokens",
        alias = "cache_creation_input_tokens"
    )]
    cache_write_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    tool_calls: Vec<TranscriptToolCall>,
}

#[derive(Debug, Deserialize)]
struct TranscriptToolCall {
    #[serde(default)]
    name: Option<String>,
}

pub fn collect(antigravity_root: &Path) -> Result<ReportData> {
    let mut data = ReportData::default();
    if !antigravity_root.exists() {
        data.warnings.push(format!(
            "Antigravity data directory not found: {}",
            antigravity_root.display()
        ));
        return Ok(data);
    }

    let summaries = load_conversation_summaries(
        &antigravity_root.join("conversation_summaries.db"),
        &mut data.warnings,
    );

    let mut collected_conversations = BTreeSet::new();

    let brain_root = antigravity_root.join("brain");
    if brain_root.exists() {
        collect_brain_transcripts(
            &brain_root,
            &summaries,
            &mut collected_conversations,
            &mut data,
        );
    }

    let conversations_root = antigravity_root.join("conversations");
    if conversations_root.exists() {
        collect_conversation_dbs(
            &conversations_root,
            &summaries,
            &collected_conversations,
            &mut data,
        );
    }

    Ok(data)
}

fn load_conversation_summaries(
    db_path: &Path,
    warnings: &mut Vec<String>,
) -> BTreeMap<String, SummaryInfo> {
    let mut summaries = BTreeMap::new();
    if !db_path.exists() {
        return summaries;
    }

    let conn = match open_sqlite_readonly(db_path) {
        Ok(conn) => conn,
        Err(err) => {
            warnings.push(format!(
                "Failed to read Antigravity database {}: {err:#}",
                db_path.display()
            ));
            return summaries;
        }
    };

    let has_table = conn
        .prepare(
            "select 1 from sqlite_master where type = 'table' and name = 'conversation_summaries'",
        )
        .and_then(|mut stmt| {
            stmt.query([])
                .and_then(|mut rows| Ok(rows.next()?.is_some()))
        })
        .unwrap_or(false);
    if !has_table {
        return summaries;
    }

    let Ok(mut stmt) = conn.prepare(
        "select conversation_id, workspace_uris, last_modified_time from conversation_summaries",
    ) else {
        return summaries;
    };

    let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1).unwrap_or_default(),
            row.get::<_, String>(2).unwrap_or_default(),
        ))
    }) else {
        return summaries;
    };

    for row in rows.flatten() {
        let (conversation_id, workspace_uris, last_modified_time) = row;
        if conversation_id.trim().is_empty() {
            continue;
        }
        let project =
            project_from_workspace_uris(&workspace_uris).unwrap_or_else(|| String::from("unknown"));
        let fallback_date = date_from_timestamp(&last_modified_time);
        summaries.insert(
            conversation_id,
            SummaryInfo {
                project,
                fallback_date,
            },
        );
    }

    summaries
}

fn collect_brain_transcripts(
    brain_root: &Path,
    summaries: &BTreeMap<String, SummaryInfo>,
    collected_conversations: &mut BTreeSet<String>,
    data: &mut ReportData,
) {
    let entries = match fs::read_dir(brain_root) {
        Ok(entries) => entries,
        Err(err) => {
            data.warnings
                .push(format!("Failed to walk Antigravity data: {err}"));
            return;
        }
    };

    let mut conv_dirs = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) if entry.path().is_dir() => conv_dirs.push(entry.path()),
            Ok(_) => {}
            Err(err) => data
                .warnings
                .push(format!("Failed to walk Antigravity data: {err}")),
        }
    }
    conv_dirs.sort();

    for conv_dir in conv_dirs {
        let Some(conversation_id) = conv_dir.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let transcript_path = find_transcript_path(&conv_dir);
        let Some(transcript_path) = transcript_path else {
            continue;
        };

        let summary = summaries.get(conversation_id);
        match collect_transcript_file(&transcript_path, conversation_id, summary) {
            Ok(file_data) => {
                collected_conversations.insert(conversation_id.to_string());
                data.merge(file_data);
            }
            Err(err) => data.warnings.push(format!(
                "Failed to read Antigravity file {}: {err:#}",
                transcript_path.display()
            )),
        }
    }
}

fn find_transcript_path(conv_dir: &Path) -> Option<PathBuf> {
    let system_path = conv_dir
        .join(".system_generated")
        .join("logs")
        .join(TRANSCRIPT_FILE_NAME);
    if system_path.is_file() {
        return Some(system_path);
    }
    let direct_path = conv_dir.join(TRANSCRIPT_FILE_NAME);
    if direct_path.is_file() {
        return Some(direct_path);
    }
    None
}

fn collect_transcript_file(
    path: &Path,
    conversation_id: &str,
    summary: Option<&SummaryInfo>,
) -> Result<ReportData> {
    let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let reader = BufReader::new(file);

    let project = summary
        .map(|info| info.project.clone())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| String::from("unknown"));
    let fallback_date = summary
        .map(|info| info.fallback_date.clone())
        .filter(|value| value != "unknown")
        .unwrap_or_else(|| String::from("unknown"));

    let mut session_date = String::from("unknown");
    let mut session_model = String::from("unknown");
    let mut usage_events = Vec::new();
    let mut tool_events = Vec::new();
    let mut warnings = Vec::new();

    for (line_index, line) in reader.lines().enumerate() {
        let line =
            line.with_context(|| format!("read line {} in {}", line_index + 1, path.display()))?;
        if line.trim().is_empty() {
            continue;
        }

        let record: TranscriptRecord = match serde_json::from_str(&line) {
            Ok(record) => record,
            Err(err) => {
                warnings.push(format!(
                    "Invalid JSON in {} line {}: {err}",
                    path.display(),
                    line_index + 1
                ));
                continue;
            }
        };

        let date = record
            .created_at
            .as_deref()
            .map(date_from_timestamp)
            .filter(|value| value != "unknown")
            .unwrap_or_else(|| fallback_date.clone());
        if session_date == "unknown" && date != "unknown" {
            session_date = date.clone();
        }

        let model = record
            .model
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("unknown")
            .to_string();
        if model != "unknown" {
            session_model = model.clone();
        }

        let step_key = record
            .step_index
            .map(|step| format!("step:{step}"))
            .unwrap_or_else(|| format!("line:{line_index}"));

        for (tool_index, tool_call) in record.tool_calls.iter().enumerate() {
            let Some(tool_name) = tool_call
                .name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
            else {
                continue;
            };
            tool_events.push(ToolEvent {
                source: Source::Antigravity,
                event_id: format!("{conversation_id}:{step_key}:tool:{tool_index}"),
                date: date.clone(),
                project: project.clone(),
                tool: tool_name.to_string(),
            });
        }

        let usage = Usage {
            input: record.input_tokens,
            cached_input: record.cache_read_tokens,
            cache_creation_input: record.cache_write_tokens,
            cache_creation_input_5m: record.cache_write_tokens,
            cache_creation_input_1h: 0,
            output: record.output_tokens,
            reasoning_output: 0,
            total: record
                .input_tokens
                .saturating_add(record.cache_read_tokens)
                .saturating_add(record.cache_write_tokens)
                .saturating_add(record.output_tokens),
        };
        if usage.computed_total() == 0 {
            continue;
        }

        usage_events.push(UsageEvent {
            source: Source::Antigravity,
            event_id: format!("{conversation_id}:{step_key}"),
            session_id: conversation_id.to_string(),
            date,
            project: project.clone(),
            model,
            usage,
        });
    }

    if session_date == "unknown" {
        session_date = fallback_date;
    }

    let mut data = ReportData::default();
    if !usage_events.is_empty() || !tool_events.is_empty() {
        data.sessions.push(SessionMeta {
            source: Source::Antigravity,
            session_id: conversation_id.to_string(),
            date: session_date,
            project,
            model: session_model,
        });
    }
    data.usage_events = usage_events;
    data.tool_events = tool_events;
    data.warnings = warnings;
    Ok(data)
}

fn collect_conversation_dbs(
    conversations_root: &Path,
    summaries: &BTreeMap<String, SummaryInfo>,
    collected_conversations: &BTreeSet<String>,
    data: &mut ReportData,
) {
    let entries = match fs::read_dir(conversations_root) {
        Ok(entries) => entries,
        Err(err) => {
            data.warnings
                .push(format!("Failed to walk Antigravity data: {err}"));
            return;
        }
    };

    let mut db_paths = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry)
                if entry.path().is_file()
                    && entry.path().extension().is_some_and(|ext| ext == "db") =>
            {
                db_paths.push(entry.path());
            }
            Ok(_) => {}
            Err(err) => data
                .warnings
                .push(format!("Failed to walk Antigravity data: {err}")),
        }
    }
    db_paths.sort();

    for db_path in db_paths {
        let Some(conversation_id) = db_path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if collected_conversations.contains(conversation_id) {
            continue;
        }
        let summary = summaries.get(conversation_id);
        match collect_conversation_db(&db_path, conversation_id, summary) {
            Ok(file_data) => data.merge(file_data),
            Err(err) => data.warnings.push(format!(
                "Failed to read Antigravity database {}: {err:#}",
                db_path.display()
            )),
        }
    }
}

fn collect_conversation_db(
    db_path: &Path,
    conversation_id: &str,
    summary: Option<&SummaryInfo>,
) -> Result<ReportData> {
    let conn = open_sqlite_readonly(db_path)?;

    let mut project = summary
        .map(|info| info.project.clone())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| String::from("unknown"));
    let fallback_date = summary
        .map(|info| info.fallback_date.clone())
        .filter(|value| value != "unknown")
        .unwrap_or_else(|| String::from("unknown"));

    if project == "unknown" {
        if let Some(uri_project) = extract_project_from_trajectory_blob(&conn) {
            project = uri_project;
        }
    }

    let mut step_dates = BTreeMap::new();
    let mut tool_events = Vec::new();
    if table_exists(&conn, "steps")? {
        let mut stmt = conn.prepare("select idx, metadata from steps order by idx")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<Vec<u8>>>(1)?.unwrap_or_default(),
            ))
        })?;
        for row in rows {
            let (idx, metadata) = row?;
            let Ok(step_idx) = u64::try_from(idx) else {
                continue;
            };
            let parsed = parse_step_metadata(&metadata);
            let date = parsed
                .timestamp_secs
                .map(date_from_epoch_secs)
                .unwrap_or_else(|| fallback_date.clone());
            if date != "unknown" {
                step_dates.insert(step_idx, date.clone());
            }
            if let Some((call_id, tool_name)) = parsed.tool_call {
                let event_id = if call_id.is_empty() {
                    format!("{conversation_id}:step:{step_idx}:tool:0")
                } else {
                    format!("{conversation_id}:{call_id}")
                };
                tool_events.push(ToolEvent {
                    source: Source::Antigravity,
                    event_id,
                    date,
                    project: project.clone(),
                    tool: tool_name,
                });
            }
        }
    }

    let mut usage_events = Vec::new();
    let mut session_date = step_dates
        .values()
        .next()
        .cloned()
        .unwrap_or_else(|| fallback_date.clone());
    let mut session_model = String::from("unknown");

    if table_exists(&conn, "gen_metadata")? {
        let mut stmt = conn.prepare("select idx, data from gen_metadata order by idx")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<Vec<u8>>>(1)?.unwrap_or_default(),
            ))
        })?;
        for row in rows {
            let (idx, blob) = row?;
            let parsed = parse_gen_metadata(&blob);
            if parsed.usage.computed_total() == 0 {
                continue;
            }
            let first_step = parsed.step_indices.first().copied();
            let date = first_step
                .and_then(|step| step_dates.get(&step).cloned())
                .unwrap_or_else(|| fallback_date.clone());
            if session_date == "unknown" && date != "unknown" {
                session_date = date.clone();
            }
            let model = parsed.model.unwrap_or_else(|| String::from("unknown"));
            if model != "unknown" {
                session_model = model.clone();
            }
            let event_id = match first_step {
                Some(step) => format!("{conversation_id}:step:{step}"),
                None => format!("{conversation_id}:gm:{idx}"),
            };
            usage_events.push(UsageEvent {
                source: Source::Antigravity,
                event_id,
                session_id: conversation_id.to_string(),
                date,
                project: project.clone(),
                model,
                usage: parsed.usage,
            });
        }
    }

    let mut data = ReportData::default();
    if !usage_events.is_empty() || !tool_events.is_empty() {
        data.sessions.push(SessionMeta {
            source: Source::Antigravity,
            session_id: conversation_id.to_string(),
            date: session_date,
            project,
            model: session_model,
        });
    }
    data.usage_events = usage_events;
    data.tool_events = tool_events;
    Ok(data)
}

fn open_sqlite_readonly(path: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .or_else(|_| {
        Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
    })
    .with_context(|| format!("open {}", path.display()))?;
    let _ = conn.busy_timeout(Duration::from_secs(2));
    let _ = conn.pragma_update(None, "query_only", "ON");
    Ok(conn)
}

fn table_exists(conn: &Connection, name: &str) -> Result<bool> {
    let mut stmt =
        conn.prepare("select 1 from sqlite_master where type = 'table' and name = ?1")?;
    let mut rows = stmt.query([name])?;
    Ok(rows.next()?.is_some())
}

fn extract_project_from_trajectory_blob(conn: &Connection) -> Option<String> {
    if !table_exists(conn, "trajectory_metadata_blob").ok()? {
        return None;
    }
    let mut stmt = conn
        .prepare("select data from trajectory_metadata_blob limit 1")
        .ok()?;
    let blob: Vec<u8> = stmt.query_row([], |row| row.get(0)).ok()?;
    let needle = b"file://";
    let start = blob.windows(needle.len()).position(|win| win == needle)?;
    let rest = &blob[start..];
    let end = rest
        .iter()
        .position(|&byte| !(0x20..0x7f).contains(&byte) || byte == b'"' || byte == b'\'')
        .unwrap_or(rest.len());
    let uri = std::str::from_utf8(&rest[..end]).ok()?;
    normalize_file_uri(uri)
}

#[derive(Default)]
struct ParsedStepMetadata {
    timestamp_secs: Option<i64>,
    tool_call: Option<(String, String)>,
}

fn parse_step_metadata(buf: &[u8]) -> ParsedStepMetadata {
    let mut out = ParsedStepMetadata::default();
    for field in ProtoIter::new(buf) {
        match (field.number, field.value) {
            (1, ProtoValue::Bytes(ts_bytes)) if out.timestamp_secs.is_none() => {
                for ts_field in ProtoIter::new(ts_bytes) {
                    if let (1, ProtoValue::Varint(secs)) = (ts_field.number, ts_field.value) {
                        out.timestamp_secs = i64::try_from(secs).ok();
                        break;
                    }
                }
            }
            (4, ProtoValue::Bytes(tc_bytes)) => {
                let mut call_id = String::new();
                let mut tool_name = String::new();
                for tc_field in ProtoIter::new(tc_bytes) {
                    match (tc_field.number, tc_field.value) {
                        (1, ProtoValue::Bytes(bytes)) => {
                            if let Ok(text) = std::str::from_utf8(bytes) {
                                call_id = text.trim().to_string();
                            }
                        }
                        (2, ProtoValue::Bytes(bytes)) => {
                            if let Ok(text) = std::str::from_utf8(bytes) {
                                tool_name = text.trim().to_string();
                            }
                        }
                        _ => {}
                    }
                }
                if !tool_name.is_empty() {
                    out.tool_call = Some((call_id, tool_name));
                }
            }
            _ => {}
        }
    }
    out
}

#[derive(Default)]
struct ParsedGenMetadata {
    step_indices: Vec<u64>,
    model: Option<String>,
    usage: Usage,
}

fn parse_gen_metadata(buf: &[u8]) -> ParsedGenMetadata {
    let mut out = ParsedGenMetadata::default();
    let mut response_model: Option<String> = None;
    let mut display_model: Option<String> = None;

    for field in ProtoIter::new(buf) {
        match (field.number, field.value) {
            (2, ProtoValue::Varint(step)) => out.step_indices.push(step),
            (2, ProtoValue::Bytes(packed)) => {
                let mut pos = 0;
                while let Some(step) = read_varint(packed, &mut pos) {
                    out.step_indices.push(step);
                }
            }
            (1, ProtoValue::Bytes(inner)) => {
                for inner_field in ProtoIter::new(inner) {
                    match (inner_field.number, inner_field.value) {
                        (4, ProtoValue::Bytes(usage_bytes)) => {
                            out.usage = parse_usage_proto(usage_bytes);
                        }
                        (19, ProtoValue::Bytes(model_bytes)) => {
                            if let Ok(text) = std::str::from_utf8(model_bytes) {
                                let trimmed = text.trim();
                                if !trimmed.is_empty() {
                                    response_model = Some(trimmed.to_string());
                                }
                            }
                        }
                        (21, ProtoValue::Bytes(model_bytes)) => {
                            if let Ok(text) = std::str::from_utf8(model_bytes) {
                                let trimmed = text.trim();
                                if !trimmed.is_empty() {
                                    display_model = Some(trimmed.to_string());
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    out.model = response_model.or(display_model);
    out
}

fn parse_usage_proto(buf: &[u8]) -> Usage {
    let mut input = 0u64;
    let mut output_total = 0u64;
    let mut cache_write = 0u64;
    let mut cache_read = 0u64;
    let mut thought_output = 0u64;
    let mut text_output = 0u64;

    for field in ProtoIter::new(buf) {
        if let ProtoValue::Varint(val) = field.value {
            match field.number {
                2 => input = val,
                3 => output_total = val,
                4 => cache_write = val,
                5 => cache_read = val,
                9 => thought_output = val,
                10 => text_output = val,
                _ => {}
            }
        }
    }

    let (output, reasoning_output) =
        if thought_output > 0 && thought_output.saturating_add(text_output) == output_total {
            (text_output, thought_output)
        } else {
            (output_total, 0)
        };

    let total = input
        .saturating_add(cache_read)
        .saturating_add(cache_write)
        .saturating_add(output)
        .saturating_add(reasoning_output);

    Usage {
        input,
        cached_input: cache_read,
        cache_creation_input: cache_write,
        cache_creation_input_5m: cache_write,
        cache_creation_input_1h: 0,
        output,
        reasoning_output,
        total,
    }
}

enum ProtoValue<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Other,
}

struct ProtoField<'a> {
    number: u32,
    value: ProtoValue<'a>,
}

struct ProtoIter<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> ProtoIter<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }
}

impl<'a> Iterator for ProtoIter<'a> {
    type Item = ProtoField<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.pos >= self.buf.len() {
            return None;
        }
        let tag = read_varint(self.buf, &mut self.pos)?;
        let number = u32::try_from(tag >> 3).ok()?;
        let wire_type = tag & 0x7;
        if number == 0 {
            self.pos = self.buf.len();
            return None;
        }
        let value = match wire_type {
            0 => ProtoValue::Varint(read_varint(self.buf, &mut self.pos)?),
            1 => {
                if self.pos + 8 > self.buf.len() {
                    self.pos = self.buf.len();
                    return None;
                }
                self.pos += 8;
                ProtoValue::Other
            }
            2 => {
                let len = usize::try_from(read_varint(self.buf, &mut self.pos)?).ok()?;
                if self
                    .pos
                    .checked_add(len)
                    .is_none_or(|end| end > self.buf.len())
                {
                    self.pos = self.buf.len();
                    return None;
                }
                let slice = &self.buf[self.pos..self.pos + len];
                self.pos += len;
                ProtoValue::Bytes(slice)
            }
            5 => {
                if self.pos + 4 > self.buf.len() {
                    self.pos = self.buf.len();
                    return None;
                }
                self.pos += 4;
                ProtoValue::Other
            }
            _ => {
                self.pos = self.buf.len();
                return None;
            }
        };
        Some(ProtoField { number, value })
    }
}

fn read_varint(buf: &[u8], pos: &mut usize) -> Option<u64> {
    let mut result = 0u64;
    let mut shift = 0u32;
    while *pos < buf.len() {
        let byte = buf[*pos];
        *pos += 1;
        result |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(result);
        }
        shift += 7;
        if shift >= 64 {
            return None;
        }
    }
    None
}

fn project_from_workspace_uris(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(uris) = serde_json::from_str::<Vec<String>>(trimmed) {
        for uri in uris {
            if let Some(path) = normalize_file_uri(&uri) {
                return Some(path);
            }
        }
        return None;
    }
    normalize_file_uri(trimmed)
}

fn normalize_file_uri(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_scheme = trimmed
        .strip_prefix("file://")
        .or_else(|| trimmed.strip_prefix("FILE://"))
        .unwrap_or(trimmed);
    let decoded = percent_decode(without_scheme);
    let normalized = strip_windows_leading_slash(&decoded);
    let normalized = normalized.trim_end_matches(['/', '\\']);
    if normalized.is_empty() {
        None
    } else {
        Some(normalized.to_string())
    }
}

fn strip_windows_leading_slash(path: &str) -> &str {
    let bytes = path.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        &path[1..]
    } else {
        path
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%' && idx + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[idx + 1]), hex_val(bytes[idx + 2])) {
                out.push((hi << 4) | lo);
                idx += 3;
                continue;
            }
        }
        out.push(bytes[idx]);
        idx += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_string())
}

fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn date_from_timestamp(timestamp: &str) -> String {
    let trimmed = timestamp.trim();
    if trimmed.is_empty() {
        return String::from("unknown");
    }
    if let Ok(parsed) = DateTime::parse_from_rfc3339(trimmed) {
        return parsed.with_timezone(&Local).format("%Y-%m-%d").to_string();
    }
    if let Ok(parsed) = DateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S%.f%:z") {
        return parsed.with_timezone(&Local).format("%Y-%m-%d").to_string();
    }
    if let Ok(parsed) = NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S%.f") {
        return parsed.format("%Y-%m-%d").to_string();
    }
    trimmed
        .get(..10)
        .filter(|prefix| {
            prefix.len() == 10 && prefix.as_bytes()[4] == b'-' && prefix.as_bytes()[7] == b'-'
        })
        .map(str::to_string)
        .unwrap_or_else(|| String::from("unknown"))
}

fn date_from_epoch_secs(secs: i64) -> String {
    DateTime::from_timestamp(secs, 0)
        .map(|dt| dt.with_timezone(&Local).format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| String::from("unknown"))
}

#[cfg(test)]
mod tests {
    use super::{collect, normalize_file_uri, project_from_workspace_uris};
    use crate::model::Source;
    use rusqlite::Connection;
    use serde_json::json;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn encode_varint(mut value: u64, out: &mut Vec<u8>) {
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            out.push(byte);
            if value == 0 {
                break;
            }
        }
    }

    fn encode_varint_field(field_number: u32, value: u64, out: &mut Vec<u8>) {
        encode_varint(u64::from(field_number) << 3, out);
        encode_varint(value, out);
    }

    fn encode_bytes_field(field_number: u32, bytes: &[u8], out: &mut Vec<u8>) {
        encode_varint((u64::from(field_number) << 3) | 2, out);
        encode_varint(bytes.len() as u64, out);
        out.extend_from_slice(bytes);
    }

    #[test]
    fn collects_transcript_usage_tools_and_summary_project() {
        let counter = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "tokencheck-antigravity-{}-{counter}",
            std::process::id()
        ));
        let logs_dir = root.join("brain/conv-1/.system_generated/logs");
        fs::create_dir_all(&logs_dir).unwrap();

        let summary_db = Connection::open(root.join("conversation_summaries.db")).unwrap();
        summary_db
            .execute_batch(
                "create table conversation_summaries (
                    conversation_id text primary key,
                    workspace_uris text not null,
                    last_modified_time text not null
                );",
            )
            .unwrap();
        summary_db
            .execute(
                "insert into conversation_summaries (conversation_id, workspace_uris, last_modified_time)
                 values (?1, ?2, ?3)",
                (
                    "conv-1",
                    r#"["file:///Users/dev/My%20Project"]"#,
                    "2026-11-28 10:00:00+00:00",
                ),
            )
            .unwrap();
        drop(summary_db);

        let lines = [
            json!({
                "step_index": 0,
                "type": "USER_INPUT",
                "created_at": "2026-11-28T10:00:00Z",
                "content": "hello"
            }),
            json!({
                "step_index": 1,
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-11-28T10:00:01Z",
                "model": "gemini-4-neon-high",
                "input_tokens": 2000,
                "cache_read_tokens": 12000,
                "output_tokens": 450,
                "tool_calls": [
                    {"name": "run_command", "args": {"CommandLine": "ls"}},
                    {"name": "read_file", "args": {"Path": "/tmp/a"}}
                ]
            }),
        ]
        .into_iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join("\n");
        fs::write(logs_dir.join("transcript.jsonl"), format!("{lines}\n")).unwrap();

        let data = collect(&root).unwrap();

        assert!(data.warnings.is_empty(), "{:?}", data.warnings);
        assert_eq!(data.sessions.len(), 1);
        assert_eq!(data.sessions[0].source, Source::Antigravity);
        assert_eq!(data.sessions[0].session_id, "conv-1");
        assert_eq!(data.sessions[0].project, "/Users/dev/My Project");
        assert_eq!(data.sessions[0].model, "gemini-4-neon-high");

        assert_eq!(data.usage_events.len(), 1);
        let event = &data.usage_events[0];
        assert_eq!(event.source, Source::Antigravity);
        assert_eq!(event.event_id, "conv-1:step:1");
        assert_eq!(event.project, "/Users/dev/My Project");
        assert_eq!(event.model, "gemini-4-neon-high");
        assert_eq!(event.usage.input, 2000);
        assert_eq!(event.usage.cached_input, 12000);
        assert_eq!(event.usage.output, 450);
        assert_eq!(event.usage.computed_total(), 14450);

        assert_eq!(data.tool_events.len(), 2);
        assert_eq!(data.tool_events[0].source, Source::Antigravity);
        assert_eq!(data.tool_events[0].tool, "run_command");
        assert_eq!(data.tool_events[1].tool, "read_file");

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn falls_back_to_conversation_sqlite_when_transcript_missing() {
        let counter = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "tokencheck-antigravity-db-{}-{counter}",
            std::process::id()
        ));
        let conv_dir = root.join("conversations");
        fs::create_dir_all(&conv_dir).unwrap();

        let conn = Connection::open(conv_dir.join("conv-db.db")).unwrap();
        conn.execute_batch(
            "create table steps (idx integer primary key, metadata blob);
             create table gen_metadata (idx integer primary key, data blob);
             create table trajectory_metadata_blob (id text primary key, data blob);",
        )
        .unwrap();

        // Step 1 metadata with timestamp 1795860468 (2026-11-28)
        let mut ts_msg = Vec::new();
        encode_varint_field(1, 1_795_860_468, &mut ts_msg);
        let mut step1_meta = Vec::new();
        encode_bytes_field(1, &ts_msg, &mut step1_meta);

        // Step 2 metadata with tool call
        let mut tool_msg = Vec::new();
        encode_bytes_field(1, b"call_123", &mut tool_msg);
        encode_bytes_field(2, b"edit_file", &mut tool_msg);
        let mut step2_meta = Vec::new();
        encode_bytes_field(1, &ts_msg, &mut step2_meta);
        encode_bytes_field(4, &tool_msg, &mut step2_meta);

        conn.execute(
            "insert into steps (idx, metadata) values (1, ?1)",
            [step1_meta],
        )
        .unwrap();
        conn.execute(
            "insert into steps (idx, metadata) values (2, ?1)",
            [step2_meta],
        )
        .unwrap();

        // gen_metadata row 0 with step_indices [1, 2], input=1000, output=300 (thought=100, text=200), cache_read=5000
        let mut usage_msg = Vec::new();
        encode_varint_field(2, 1000, &mut usage_msg);
        encode_varint_field(3, 300, &mut usage_msg);
        encode_varint_field(5, 5000, &mut usage_msg);
        encode_varint_field(9, 100, &mut usage_msg);
        encode_varint_field(10, 200, &mut usage_msg);

        let mut inner = Vec::new();
        encode_bytes_field(4, &usage_msg, &mut inner);
        encode_bytes_field(19, b"gemini-4-neon", &mut inner);

        let mut step_indices = Vec::new();
        encode_varint(1, &mut step_indices);
        encode_varint(2, &mut step_indices);

        let mut gm_blob = Vec::new();
        encode_bytes_field(2, &step_indices, &mut gm_blob);
        encode_bytes_field(1, &inner, &mut gm_blob);

        conn.execute(
            "insert into gen_metadata (idx, data) values (0, ?1)",
            [gm_blob],
        )
        .unwrap();
        conn.execute(
            "insert into trajectory_metadata_blob (id, data) values ('main', ?1)",
            [b"\x12file:///Users/dev/workspace-db\x00".as_slice()],
        )
        .unwrap();
        drop(conn);

        let data = collect(&root).unwrap();

        assert!(data.warnings.is_empty(), "{:?}", data.warnings);
        assert_eq!(data.sessions.len(), 1);
        assert_eq!(data.sessions[0].session_id, "conv-db");
        assert_eq!(data.sessions[0].project, "/Users/dev/workspace-db");
        assert_eq!(data.usage_events.len(), 1);
        let event = &data.usage_events[0];
        assert_eq!(event.event_id, "conv-db:step:1");
        assert_eq!(event.model, "gemini-4-neon");
        assert_eq!(event.usage.input, 1000);
        assert_eq!(event.usage.cached_input, 5000);
        assert_eq!(event.usage.output, 200);
        assert_eq!(event.usage.reasoning_output, 100);
        assert_eq!(event.usage.computed_total(), 6300);
        assert_eq!(data.tool_events.len(), 1);
        assert_eq!(data.tool_events[0].tool, "edit_file");

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn normalizes_workspace_uris_with_percent_encoding_and_windows_drive() {
        assert_eq!(
            project_from_workspace_uris(r#"["file:///Users/dev/My%20Repo/"]"#),
            Some(String::from("/Users/dev/My Repo"))
        );
        assert_eq!(
            normalize_file_uri("file:///C:/Users/dev/code"),
            Some(String::from("C:/Users/dev/code"))
        );
    }

    #[test]
    fn reports_missing_root_as_warning() {
        let root = std::env::temp_dir().join(format!(
            "tokencheck-antigravity-missing-{}",
            std::process::id()
        ));
        let data = collect(&root).unwrap();
        assert_eq!(
            data.warnings,
            vec![format!(
                "Antigravity data directory not found: {}",
                root.display()
            )]
        );
    }
}
