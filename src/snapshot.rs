use crate::model::{ReportData, SessionMeta, Source, ToolEvent, Usage, UsageEvent};
use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MergeSummary {
    pub sessions_added: usize,
    pub usage_events_added: usize,
    pub usage_events_upgraded: usize,
    pub tool_events_added: usize,
}

impl MergeSummary {
    pub fn changed(self) -> bool {
        self.sessions_added > 0
            || self.usage_events_added > 0
            || self.usage_events_upgraded > 0
            || self.tool_events_added > 0
    }
}

pub fn load(path: &Path) -> Result<ReportData> {
    let content = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let mut data = serde_json::from_str::<ReportData>(&content)
        .with_context(|| format!("parse {}", path.display()))?;
    normalize_event_ids(&mut data);
    Ok(data)
}

pub fn load_or_default(path: &Path) -> Result<ReportData> {
    if path.exists() {
        load(path)
    } else {
        Ok(ReportData::default())
    }
}

pub fn machine_shard_path(base: &Path, machine: &str) -> PathBuf {
    let machine = machine.trim().trim_matches('.');
    let Some(stem) = base.file_stem().and_then(|s| s.to_str()) else {
        return base.to_path_buf();
    };
    if machine.is_empty() || stem.ends_with(&format!(".{machine}")) {
        return base.to_path_buf();
    }
    let file_name = match base.extension().and_then(|e| e.to_str()) {
        Some(ext) if !ext.is_empty() => format!("{stem}.{machine}.{ext}"),
        _ => format!("{stem}.{machine}"),
    };
    match base.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(file_name),
        _ => PathBuf::from(file_name),
    }
}

pub fn discover_snapshot_files(base: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    if base.exists() {
        files.push(base.to_path_buf());
    }

    let Some(stem) = base.file_stem().and_then(|s| s.to_str()) else {
        return files;
    };
    let ext = base.extension().and_then(|e| e.to_str());
    let prefix = format!("{stem}.");
    let suffix = ext.filter(|e| !e.is_empty()).map(|e| format!(".{e}"));
    let parent = base.parent().filter(|p| !p.as_os_str().is_empty());
    let read_dir_path = parent.unwrap_or_else(|| Path::new("."));

    let Ok(entries) = fs::read_dir(read_dir_path) else {
        return files;
    };

    let mut shards = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let Some(rest) = name.strip_prefix(&prefix) else {
            continue;
        };
        let shard = match &suffix {
            Some(suffix) => match rest.strip_suffix(suffix.as_str()) {
                Some(shard) => shard,
                None => continue,
            },
            None => {
                if rest == "tmp" {
                    continue;
                }
                rest
            }
        };
        if shard.is_empty() || shard.contains('.') {
            continue;
        }
        let shard_path = match parent {
            Some(parent) => parent.join(&name),
            None => PathBuf::from(&name),
        };
        if shard_path != base {
            shards.push((name, shard_path));
        }
    }

    shards.sort_by(|left, right| left.0.cmp(&right.0));
    files.extend(shards.into_iter().map(|(_, path)| path));
    files
}

pub fn load_merged(base: &Path) -> Result<ReportData> {
    let files = discover_snapshot_files(base);
    if files.is_empty() {
        return load(base);
    }

    let mut iter = files.into_iter();
    let first = iter.next().expect("checked non-empty");
    let mut merged = load(&first)?;
    for path in iter {
        let incoming = load(&path)?;
        merge_preserving_growth(&mut merged, incoming);
    }
    Ok(merged)
}

pub fn save(path: &Path, data: &ReportData) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let mut content = serde_json::to_string_pretty(data)?;
    content.push('\n');
    let tmp_path = path.with_extension("tmp");
    fs::write(&tmp_path, content).with_context(|| format!("write {}", tmp_path.display()))?;
    fs::rename(&tmp_path, path)
        .with_context(|| format!("replace {} with {}", path.display(), tmp_path.display()))?;
    Ok(())
}

pub fn merge_preserving_growth(
    existing: &mut ReportData,
    mut incoming: ReportData,
) -> MergeSummary {
    normalize_event_ids(existing);
    normalize_event_ids(&mut incoming);

    let mut summary = MergeSummary::default();
    merge_sessions(existing, incoming.sessions, &mut summary);
    merge_usage_events(existing, incoming.usage_events, &mut summary);
    merge_tool_events(existing, incoming.tool_events, &mut summary);
    existing.warnings.clear();
    sort_data(existing);
    summary
}

fn normalize_event_ids(data: &mut ReportData) {
    for event in &mut data.usage_events {
        if event.event_id.is_empty() {
            event.event_id = usage_event_fallback_id(event);
        }
    }
    for event in &mut data.tool_events {
        if event.event_id.is_empty() {
            event.event_id = tool_event_fallback_id(event);
        }
    }
}

fn merge_sessions(
    existing: &mut ReportData,
    incoming: Vec<SessionMeta>,
    summary: &mut MergeSummary,
) {
    let mut sessions = existing
        .sessions
        .drain(..)
        .map(|session| (session_key(&session), session))
        .collect::<BTreeMap<_, _>>();
    for session in incoming {
        let key = session_key(&session);
        if let std::collections::btree_map::Entry::Vacant(entry) = sessions.entry(key) {
            entry.insert(session);
            summary.sessions_added += 1;
        }
    }
    existing.sessions = sessions.into_values().collect();
}

fn merge_usage_events(
    existing: &mut ReportData,
    incoming: Vec<UsageEvent>,
    summary: &mut MergeSummary,
) {
    drop_legacy_codex_usage_events_replaced_by_split_events(existing, &incoming);

    let mut events = existing
        .usage_events
        .drain(..)
        .map(|event| (usage_event_key(&event), event))
        .collect::<BTreeMap<_, _>>();
    for event in incoming {
        let key = usage_event_key(&event);
        match events.get_mut(&key) {
            Some(existing) if should_upgrade_usage_event(existing, &event) => {
                *existing = event;
                summary.usage_events_upgraded += 1;
            }
            Some(_) => {}
            None => {
                events.insert(key, event);
                summary.usage_events_added += 1;
            }
        }
    }
    existing.usage_events = events.into_values().collect();
}

fn should_upgrade_usage_event(existing: &UsageEvent, incoming: &UsageEvent) -> bool {
    let existing_total = existing.usage.computed_total();
    let incoming_total = incoming.usage.computed_total();
    if incoming_total > existing_total {
        return true;
    }
    if incoming_total < existing_total {
        return false;
    }

    let existing_unattributed = unattributed_cache_creation(&existing.usage);
    let incoming_unattributed = unattributed_cache_creation(&incoming.usage);
    (existing_unattributed > 0 && incoming_unattributed < existing_unattributed)
        || incoming.usage.cache_creation_input_1h > existing.usage.cache_creation_input_1h
        || incoming.usage.cached_input > existing.usage.cached_input
        || incoming.usage.cache_creation_input > existing.usage.cache_creation_input
}

fn unattributed_cache_creation(usage: &Usage) -> u64 {
    usage.cache_creation_input.saturating_sub(
        usage
            .cache_creation_input_5m
            .saturating_add(usage.cache_creation_input_1h),
    )
}

fn drop_legacy_codex_usage_events_replaced_by_split_events(
    existing: &mut ReportData,
    incoming: &[UsageEvent],
) {
    let split_sessions = incoming
        .iter()
        .filter(|event| is_split_codex_usage_event(event))
        .map(|event| event.session_id.clone())
        .collect::<BTreeSet<_>>();
    if split_sessions.is_empty() {
        return;
    }

    existing.usage_events.retain(|event| {
        !(is_legacy_codex_usage_event(event) && split_sessions.contains(&event.session_id))
    });
}

fn is_split_codex_usage_event(event: &UsageEvent) -> bool {
    event.source == Source::Codex
        && event
            .event_id
            .starts_with(&format!("{}:token_count:", event.session_id))
}

fn is_legacy_codex_usage_event(event: &UsageEvent) -> bool {
    event.source == Source::Codex && event.event_id == event.session_id
}

fn merge_tool_events(
    existing: &mut ReportData,
    incoming: Vec<ToolEvent>,
    summary: &mut MergeSummary,
) {
    let mut events = existing
        .tool_events
        .drain(..)
        .map(|event| (tool_event_key(&event), event))
        .collect::<BTreeMap<_, _>>();
    for event in incoming {
        let key = tool_event_key(&event);
        if let std::collections::btree_map::Entry::Vacant(entry) = events.entry(key) {
            entry.insert(event);
            summary.tool_events_added += 1;
        }
    }
    existing.tool_events = events.into_values().collect();
}

fn sort_data(data: &mut ReportData) {
    data.sessions.sort_by_key(session_key);
    data.usage_events.sort_by_key(usage_event_key);
    data.tool_events.sort_by_key(tool_event_key);
}

fn session_key(session: &SessionMeta) -> (Source, String) {
    (session.source, session.session_id.clone())
}

fn usage_event_key(event: &UsageEvent) -> (Source, String) {
    (event.source, event.event_id.clone())
}

fn tool_event_key(event: &ToolEvent) -> (Source, String) {
    (event.source, event.event_id.clone())
}

fn usage_event_fallback_id(event: &UsageEvent) -> String {
    format!(
        "{}:{}:{}:{}:{}:{}",
        event.source.label(),
        event.session_id,
        event.date,
        event.project,
        event.model,
        event.usage.computed_total()
    )
}

fn tool_event_fallback_id(event: &ToolEvent) -> String {
    format!(
        "{}:{}:{}:{}",
        event.source.label(),
        event.date,
        event.project,
        event.tool
    )
}

#[cfg(test)]
mod tests {
    use super::{
        discover_snapshot_files, load_merged, machine_shard_path, merge_preserving_growth, save,
    };
    use crate::model::{ReportData, Source, Usage, UsageEvent};
    use std::fs;
    use std::path::Path;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn keeps_existing_usage_when_incoming_is_smaller() {
        let mut existing = ReportData {
            usage_events: vec![usage_event("event-1", 100)],
            ..ReportData::default()
        };
        let incoming = ReportData {
            usage_events: vec![usage_event("event-1", 50)],
            ..ReportData::default()
        };

        let summary = merge_preserving_growth(&mut existing, incoming);

        assert!(!summary.changed());
        assert_eq!(existing.usage_events[0].usage.computed_total(), 100);
    }

    #[test]
    fn upgrades_existing_usage_when_incoming_is_larger() {
        let mut existing = ReportData {
            usage_events: vec![usage_event("event-1", 100)],
            ..ReportData::default()
        };
        let incoming = ReportData {
            usage_events: vec![usage_event("event-1", 150)],
            ..ReportData::default()
        };

        let summary = merge_preserving_growth(&mut existing, incoming);

        assert_eq!(summary.usage_events_upgraded, 1);
        assert_eq!(existing.usage_events[0].usage.computed_total(), 150);
    }

    #[test]
    fn adds_new_usage_events_without_dropping_existing_events() {
        let mut existing = ReportData {
            usage_events: vec![usage_event("event-1", 100)],
            ..ReportData::default()
        };
        let incoming = ReportData {
            usage_events: vec![usage_event("event-2", 200)],
            ..ReportData::default()
        };

        let summary = merge_preserving_growth(&mut existing, incoming);

        assert_eq!(summary.usage_events_added, 1);
        assert_eq!(existing.usage_events.len(), 2);
    }

    #[test]
    fn replaces_legacy_codex_session_usage_with_split_token_count_events() {
        let mut legacy = usage_event("session", 100);
        legacy.session_id = String::from("session");
        let mut split = usage_event("session:token_count:3", 40);
        split.session_id = String::from("session");
        let mut existing = ReportData {
            usage_events: vec![legacy],
            ..ReportData::default()
        };
        let incoming = ReportData {
            usage_events: vec![split],
            ..ReportData::default()
        };

        let summary = merge_preserving_growth(&mut existing, incoming);

        assert_eq!(summary.usage_events_added, 1);
        assert_eq!(existing.usage_events.len(), 1);
        assert_eq!(existing.usage_events[0].event_id, "session:token_count:3");
    }

    #[test]
    fn upgrades_equal_total_usage_when_cache_fields_improve_and_is_idempotent() {
        let mut existing_event = usage_event("event-1", 1000);
        existing_event.usage = Usage {
            input: 100,
            cached_input: 500,
            cache_creation_input: 300,
            cache_creation_input_5m: 0,
            cache_creation_input_1h: 0,
            output: 100,
            reasoning_output: 0,
            total: 1000,
        };
        let mut improved_event = existing_event.clone();
        improved_event.usage.cache_creation_input_5m = 100;
        improved_event.usage.cache_creation_input_1h = 200;

        let mut existing = ReportData {
            usage_events: vec![existing_event],
            ..ReportData::default()
        };
        let incoming = ReportData {
            usage_events: vec![improved_event.clone()],
            ..ReportData::default()
        };

        let summary = merge_preserving_growth(&mut existing, incoming);
        assert_eq!(summary.usage_events_upgraded, 1);
        assert_eq!(existing.usage_events[0].usage.cache_creation_input_5m, 100);
        assert_eq!(existing.usage_events[0].usage.cache_creation_input_1h, 200);

        let repeat = merge_preserving_growth(
            &mut existing,
            ReportData {
                usage_events: vec![improved_event],
                ..ReportData::default()
            },
        );
        assert!(!repeat.changed());
    }

    #[test]
    fn resolves_machine_shard_paths_cleanly_and_idempotently() {
        assert_eq!(
            machine_shard_path(Path::new("data/tokencheck.json"), "macmini-ethan"),
            Path::new("data/tokencheck.macmini-ethan.json")
        );
        assert_eq!(
            machine_shard_path(
                Path::new("data/tokencheck.macmini-ethan.json"),
                "macmini-ethan"
            ),
            Path::new("data/tokencheck.macmini-ethan.json")
        );
        assert_eq!(
            machine_shard_path(Path::new("data/tokencheck"), "macbook"),
            Path::new("data/tokencheck.macbook")
        );
    }

    #[test]
    fn discovers_and_merges_base_and_machine_shards_while_ignoring_tmp_and_unrelated_files() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("tokencheck-shards-{nonce}"));
        fs::create_dir_all(&dir).unwrap();
        let base = dir.join("tokencheck.json");
        let mac_a = dir.join("tokencheck.mac-a.json");
        let mac_b = dir.join("tokencheck.mac-b.json");

        save(
            &base,
            &ReportData {
                usage_events: vec![usage_event("ev-base", 100), usage_event("ev-shared", 100)],
                ..ReportData::default()
            },
        )
        .unwrap();
        save(
            &mac_a,
            &ReportData {
                usage_events: vec![usage_event("ev-a", 200), usage_event("ev-shared", 150)],
                ..ReportData::default()
            },
        )
        .unwrap();
        save(
            &mac_b,
            &ReportData {
                usage_events: vec![usage_event("ev-b", 300)],
                ..ReportData::default()
            },
        )
        .unwrap();
        fs::write(dir.join("tokencheck.tmp"), "{}").unwrap();
        fs::write(dir.join("tokencheck.a.b.json"), "{}").unwrap();
        fs::write(dir.join("other.json"), "{}").unwrap();

        let discovered = discover_snapshot_files(&base);
        assert_eq!(discovered, vec![base.clone(), mac_a, mac_b]);

        let merged = load_merged(&base).unwrap();
        assert_eq!(merged.usage_events.len(), 4);
        let shared = merged
            .usage_events
            .iter()
            .find(|event| event.event_id == "ev-shared")
            .unwrap();
        assert_eq!(shared.usage.computed_total(), 150);

        fs::remove_dir_all(dir).unwrap();
    }

    fn usage_event(event_id: &str, total: u64) -> UsageEvent {
        UsageEvent {
            source: Source::Codex,
            event_id: event_id.to_string(),
            session_id: String::from("session"),
            date: String::from("2026-03-01"),
            project: String::from("/tmp/project"),
            model: String::from("gpt-5.4"),
            usage: Usage {
                total,
                ..Usage::default()
            },
        }
    }
}
