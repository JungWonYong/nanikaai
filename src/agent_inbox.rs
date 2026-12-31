//! Background Delegation Notification Inbox & Unread Digest (`SPEC-AGT-08`).
//!
//! Unifies background routine executions, Chalkboard Sentinel approval requests/completions,
//! folder organizer dry-run/undo notices, and external local MCP tool results into a single
//! local-first, secret-redacted notification inbox (`~/.nanikaai/agent_inbox.json`, max 64 items)
//! with unread counters, filtering, pinning, and instant Markdown/balloon digests.

use crate::agent_secretary::redact_agent_secrets;
use crate::i18n::UiLang;
use crate::morning_briefing::escape_sakura_plain;
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub const MAX_INBOX_ITEMS: usize = 64;
pub const INBOX_FILE_NAME: &str = "agent_inbox.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxSource {
    Routine,
    Mission,
    Organizer,
    Mcp,
    System,
}

impl InboxSource {
    pub fn as_str(self) -> &'static str {
        match self {
            InboxSource::Routine => "routine",
            InboxSource::Mission => "mission",
            InboxSource::Organizer => "organizer",
            InboxSource::Mcp => "mcp",
            InboxSource::System => "system",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "routine" | "routines" | "schedule" | "루틴" | "ルーチン" => InboxSource::Routine,
            "mission" | "agent" | "chalkboard" | "미션" | "칠판" | "ミッション" => {
                InboxSource::Mission
            }
            "organizer" | "organize" | "folder" | "폴더" | "정리" | "整理" => {
                InboxSource::Organizer
            }
            "mcp" | "mcp_hub" | "tool" | "외부mcp" => InboxSource::Mcp,
            _ => InboxSource::System,
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            InboxSource::Routine => "⏰",
            InboxSource::Mission => "🖍",
            InboxSource::Organizer => "🗂",
            InboxSource::Mcp => "🔌",
            InboxSource::System => "🔔",
        }
    }

    pub fn label(self, lang: UiLang) -> &'static str {
        match (self, lang) {
            (InboxSource::Routine, UiLang::Ko) => "루틴",
            (InboxSource::Routine, UiLang::Ja) => "ルーチン",
            (InboxSource::Routine, UiLang::En) => "Routine",
            (InboxSource::Mission, UiLang::Ko) => "미션",
            (InboxSource::Mission, UiLang::Ja) => "ミッション",
            (InboxSource::Mission, UiLang::En) => "Mission",
            (InboxSource::Organizer, UiLang::Ko) => "폴더",
            (InboxSource::Organizer, UiLang::Ja) => "整理",
            (InboxSource::Organizer, UiLang::En) => "Folder",
            (InboxSource::Mcp, UiLang::Ko) => "MCP",
            (InboxSource::Mcp, UiLang::Ja) => "MCP",
            (InboxSource::Mcp, UiLang::En) => "MCP",
            (InboxSource::System, UiLang::Ko) => "시스템",
            (InboxSource::System, UiLang::Ja) => "システム",
            (InboxSource::System, UiLang::En) => "System",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxSeverity {
    PendingApproval,
    Completed,
    Error,
    Info,
}

impl InboxSeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            InboxSeverity::PendingApproval => "pending_approval",
            InboxSeverity::Completed => "completed",
            InboxSeverity::Error => "error",
            InboxSeverity::Info => "info",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pending" | "pending_approval" | "approval" | "waiting" | "승인대기" | "承認待ち" => {
                InboxSeverity::PendingApproval
            }
            "done" | "completed" | "success" | "ok" | "완료" | "完了" => {
                InboxSeverity::Completed
            }
            "error" | "err" | "failed" | "fail" | "blocked" | "오류" | "エラー" => {
                InboxSeverity::Error
            }
            _ => InboxSeverity::Info,
        }
    }

    pub fn priority(self) -> u8 {
        match self {
            InboxSeverity::PendingApproval => 0,
            InboxSeverity::Error => 1,
            InboxSeverity::Completed => 2,
            InboxSeverity::Info => 3,
        }
    }

    pub fn badge(self, lang: UiLang) -> &'static str {
        match (self, lang) {
            (InboxSeverity::PendingApproval, UiLang::Ko) => "승인대기",
            (InboxSeverity::PendingApproval, UiLang::Ja) => "承認待ち",
            (InboxSeverity::PendingApproval, UiLang::En) => "Approval",
            (InboxSeverity::Completed, UiLang::Ko) => "완료",
            (InboxSeverity::Completed, UiLang::Ja) => "完了",
            (InboxSeverity::Completed, UiLang::En) => "Done",
            (InboxSeverity::Error, UiLang::Ko) => "오류",
            (InboxSeverity::Error, UiLang::Ja) => "エラー",
            (InboxSeverity::Error, UiLang::En) => "Error",
            (InboxSeverity::Info, UiLang::Ko) => "안내",
            (InboxSeverity::Info, UiLang::Ja) => "案内",
            (InboxSeverity::Info, UiLang::En) => "Info",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InboxFilter {
    #[default]
    All,
    Unread,
    Pending,
    Done,
    Error,
    Pinned,
}

impl InboxFilter {
    pub fn as_str(self) -> &'static str {
        match self {
            InboxFilter::All => "all",
            InboxFilter::Unread => "unread",
            InboxFilter::Pending => "pending",
            InboxFilter::Done => "done",
            InboxFilter::Error => "error",
            InboxFilter::Pinned => "pinned",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "unread" | "new" | "미확인" | "未読" | "未確認" => InboxFilter::Unread,
            "pending" | "approval" | "pending_approval" | "승인대기" | "承認待ち" => {
                InboxFilter::Pending
            }
            "done" | "completed" | "완료" | "完了" => InboxFilter::Done,
            "error" | "err" | "failed" | "오류" | "エラー" => InboxFilter::Error,
            "pinned" | "pin" | "핀" | "固定" => InboxFilter::Pinned,
            _ => InboxFilter::All,
        }
    }

    pub fn label(self, lang: UiLang) -> &'static str {
        match (self, lang) {
            (InboxFilter::All, UiLang::Ko) => "전체",
            (InboxFilter::All, UiLang::Ja) => "すべて",
            (InboxFilter::All, UiLang::En) => "All",
            (InboxFilter::Unread, UiLang::Ko) => "미확인",
            (InboxFilter::Unread, UiLang::Ja) => "未確認",
            (InboxFilter::Unread, UiLang::En) => "Unread",
            (InboxFilter::Pending, UiLang::Ko) => "승인대기",
            (InboxFilter::Pending, UiLang::Ja) => "承認待ち",
            (InboxFilter::Pending, UiLang::En) => "Pending",
            (InboxFilter::Done, UiLang::Ko) => "완료",
            (InboxFilter::Done, UiLang::Ja) => "完了",
            (InboxFilter::Done, UiLang::En) => "Done",
            (InboxFilter::Error, UiLang::Ko) => "오류",
            (InboxFilter::Error, UiLang::Ja) => "エラー",
            (InboxFilter::Error, UiLang::En) => "Errors",
            (InboxFilter::Pinned, UiLang::Ko) => "핀 고정",
            (InboxFilter::Pinned, UiLang::Ja) => "ピン固定",
            (InboxFilter::Pinned, UiLang::En) => "Pinned",
        }
    }

    pub fn matches(self, item: &InboxEntry) -> bool {
        match self {
            InboxFilter::All => true,
            InboxFilter::Unread => !item.read,
            InboxFilter::Pending => item.severity == InboxSeverity::PendingApproval,
            InboxFilter::Done => item.severity == InboxSeverity::Completed,
            InboxFilter::Error => item.severity == InboxSeverity::Error,
            InboxFilter::Pinned => item.pinned,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InboxEntry {
    pub id: u64,
    pub created_at: String,
    pub source: InboxSource,
    pub severity: InboxSeverity,
    pub title: String,
    pub summary: String,
    #[serde(default)]
    pub action_hint: String,
    #[serde(default)]
    pub read: bool,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InboxStoreData {
    #[serde(default = "default_next_id")]
    pub next_id: u64,
    #[serde(default)]
    pub items: Vec<InboxEntry>,
}

fn default_next_id() -> u64 {
    1
}

impl Default for InboxStoreData {
    fn default() -> Self {
        Self {
            next_id: 1,
            items: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InboxDigest {
    pub total_count: usize,
    pub unread_count: usize,
    pub pending_count: usize,
    pub unread_pending_count: usize,
    pub unread_completed_count: usize,
    pub unread_error_count: usize,
    pub pinned_count: usize,
    pub headline: String,
    pub highlights: Vec<InboxEntry>,
    pub markdown: String,
}

#[derive(Default)]
struct InboxRuntime {
    store: InboxStoreData,
    storage_dir: Option<PathBuf>,
}

static GLOBAL_INBOX: OnceLock<Mutex<InboxRuntime>> = OnceLock::new();

fn global_inbox_slot() -> &'static Mutex<InboxRuntime> {
    GLOBAL_INBOX.get_or_init(|| Mutex::new(InboxRuntime::default()))
}

fn clean_inbox_text(raw: &str, max_chars: usize) -> String {
    let redacted = redact_agent_secrets(raw);
    let collapsed: String = redacted
        .chars()
        .map(|c| match c {
            '\r' | '\n' | '\t' => ' ',
            '\u{2715}' | '\u{2717}' => '×',
            c if c.is_control() => ' ',
            other => other,
        })
        .collect();
    let trimmed = collapsed.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    let mut count = 0usize;
    for ch in trimmed.chars() {
        if count >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
        count += 1;
    }
    out
}

pub fn inbox_file_path(config_dir: &Path) -> PathBuf {
    config_dir.join(INBOX_FILE_NAME)
}

pub fn load_inbox_store(config_dir: &Path) -> InboxStoreData {
    let path = inbox_file_path(config_dir);
    let Ok(raw) = fs::read_to_string(&path) else {
        return InboxStoreData::default();
    };
    let mut data: InboxStoreData = serde_json::from_str(&raw).unwrap_or_default();
    let max_existing = data.items.iter().map(|i| i.id).max().unwrap_or(0);
    if data.next_id <= max_existing {
        data.next_id = max_existing.saturating_add(1);
    }
    for item in &mut data.items {
        item.title = clean_inbox_text(&item.title, 100);
        item.summary = clean_inbox_text(&item.summary, 200);
        item.action_hint = clean_inbox_text(&item.action_hint, 64);
    }
    prune_inbox_store(&mut data);
    data
}

pub fn save_inbox_store(config_dir: &Path, data: &InboxStoreData) -> Result<(), String> {
    fs::create_dir_all(config_dir)
        .map_err(|e| format!("Failed to create inbox directory: {e}"))?;
    let path = inbox_file_path(config_dir);
    let body = serde_json::to_string_pretty(data)
        .map_err(|e| format!("Failed to serialize inbox store: {e}"))?;
    // Identical-content dirty-check skip avoids unnecessary disk writes & atomic renames.
    if let Ok(existing) = fs::read_to_string(&path) {
        if existing == body {
            return Ok(());
        }
    }
    let tmp = config_dir.join(format!("{INBOX_FILE_NAME}.tmp"));
    fs::write(&tmp, body).map_err(|e| format!("Failed to write inbox temp file: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, &path).map_err(|e| format!("Failed to commit inbox file: {e}"))?;
    Ok(())
}

fn prune_inbox_store(store: &mut InboxStoreData) {
    while store.items.len() > MAX_INBOX_ITEMS {
        // First evict oldest unpinned read item
        if let Some(pos) = store.items.iter().rposition(|i| !i.pinned && i.read) {
            store.items.remove(pos);
        } else if let Some(pos) = store.items.iter().rposition(|i| !i.pinned) {
            // Next evict oldest unpinned item
            store.items.remove(pos);
        } else {
            // If everything is pinned, evict oldest item
            store.items.pop();
        }
    }
}

pub fn push_entry_in_store(
    store: &mut InboxStoreData,
    source: InboxSource,
    severity: InboxSeverity,
    title: &str,
    summary: &str,
    action_hint: &str,
) -> Result<InboxEntry, String> {
    let clean_title = clean_inbox_text(title, 100);
    if clean_title.is_empty() {
        return Err("Notification 'title' cannot be empty.".to_string());
    }
    let clean_summary = clean_inbox_text(summary, 200);
    let clean_hint = clean_inbox_text(action_hint, 64);
    let id = store.next_id.max(1);
    store.next_id = id.saturating_add(1);
    let entry = InboxEntry {
        id,
        created_at: Local::now().format("%m-%d %H:%M").to_string(),
        source,
        severity,
        title: clean_title,
        summary: clean_summary,
        action_hint: clean_hint,
        read: false,
        pinned: false,
    };
    store.items.insert(0, entry.clone());
    prune_inbox_store(store);
    Ok(entry)
}

pub fn push_inbox_item(
    config_dir: &Path,
    source: InboxSource,
    severity: InboxSeverity,
    title: &str,
    summary: &str,
    action_hint: &str,
    persist: bool,
) -> Result<InboxEntry, String> {
    let mut store = load_inbox_store(config_dir);
    let entry = push_entry_in_store(&mut store, source, severity, title, summary, action_hint)?;
    if persist {
        save_inbox_store(config_dir, &store)?;
        sync_global_if_matching_dir(config_dir, &store);
    }
    Ok(entry)
}

pub fn mark_inbox_read(
    config_dir: &Path,
    id: u64,
    read: bool,
    persist: bool,
) -> Result<InboxEntry, String> {
    if id == 0 {
        return Err("Invalid inbox item id (0).".to_string());
    }
    let mut store = load_inbox_store(config_dir);
    let Some(item) = store.items.iter_mut().find(|i| i.id == id) else {
        return Err(format!("Inbox item #{id} not found."));
    };
    item.read = read;
    let out = item.clone();
    if persist {
        save_inbox_store(config_dir, &store)?;
        sync_global_if_matching_dir(config_dir, &store);
    }
    Ok(out)
}

pub fn mark_all_inbox_read(config_dir: &Path, persist: bool) -> Result<usize, String> {
    let mut store = load_inbox_store(config_dir);
    let mut changed = 0usize;
    for item in &mut store.items {
        if !item.read {
            item.read = true;
            changed += 1;
        }
    }
    if persist && changed > 0 {
        save_inbox_store(config_dir, &store)?;
        sync_global_if_matching_dir(config_dir, &store);
    }
    Ok(changed)
}

pub fn toggle_inbox_pin(
    config_dir: &Path,
    id: u64,
    persist: bool,
) -> Result<InboxEntry, String> {
    if id == 0 {
        return Err("Invalid inbox item id (0).".to_string());
    }
    let mut store = load_inbox_store(config_dir);
    let Some(item) = store.items.iter_mut().find(|i| i.id == id) else {
        return Err(format!("Inbox item #{id} not found."));
    };
    item.pinned = !item.pinned;
    let out = item.clone();
    if persist {
        save_inbox_store(config_dir, &store)?;
        sync_global_if_matching_dir(config_dir, &store);
    }
    Ok(out)
}

pub fn dismiss_inbox_item(config_dir: &Path, id: u64, persist: bool) -> Result<bool, String> {
    if id == 0 {
        return Err("Invalid inbox item id (0).".to_string());
    }
    let mut store = load_inbox_store(config_dir);
    let before = store.items.len();
    store.items.retain(|i| i.id != id);
    let removed = store.items.len() < before;
    if !removed {
        return Err(format!("Inbox item #{id} not found."));
    }
    if persist {
        save_inbox_store(config_dir, &store)?;
        sync_global_if_matching_dir(config_dir, &store);
    }
    Ok(true)
}

pub fn clear_inbox_items(
    config_dir: &Path,
    clear_all: bool,
    persist: bool,
) -> Result<usize, String> {
    let mut store = load_inbox_store(config_dir);
    let before = store.items.len();
    if clear_all {
        store.items.clear();
    } else {
        // Clear read & unpinned items only
        store.items.retain(|i| !i.read || i.pinned);
    }
    let removed = before.saturating_sub(store.items.len());
    if persist && removed > 0 {
        save_inbox_store(config_dir, &store)?;
        sync_global_if_matching_dir(config_dir, &store);
    }
    Ok(removed)
}

// === Global Runtime Cache (synchronized with Chalkboard & automatic secretary producers) ===

fn sync_global_if_matching_dir(config_dir: &Path, store: &InboxStoreData) {
    let mut g = global_inbox_slot().lock().unwrap_or_else(|e| e.into_inner());
    if g.storage_dir.as_deref() == Some(config_dir) {
        g.store = store.clone();
    }
}

pub fn init_inbox_storage(config_dir: &Path) {
    let loaded = load_inbox_store(config_dir);
    let mut g = global_inbox_slot().lock().unwrap_or_else(|e| e.into_inner());
    g.storage_dir = Some(config_dir.to_path_buf());
    g.store = loaded;
}

pub fn current_global_inbox_snapshot() -> InboxStoreData {
    let g = global_inbox_slot().lock().unwrap_or_else(|e| e.into_inner());
    g.store.clone()
}

pub fn global_inbox_unread_counts() -> (usize, usize) {
    let g = global_inbox_slot().lock().unwrap_or_else(|e| e.into_inner());
    let unread = g.store.items.iter().filter(|i| !i.read).count();
    let pending = g
        .store
        .items
        .iter()
        .filter(|i| !i.read && i.severity == InboxSeverity::PendingApproval)
        .count();
    (unread, pending)
}

/// Pushes a delegation notification into the process-wide inbox runtime.
/// Persists to disk only when `init_inbox_storage` has been called for this process.
pub fn push_global_inbox_item(
    source: InboxSource,
    severity: InboxSeverity,
    title: &str,
    summary: &str,
    action_hint: &str,
) -> Option<InboxEntry> {
    let mut g = global_inbox_slot().lock().unwrap_or_else(|e| e.into_inner());
    let Ok(entry) = push_entry_in_store(&mut g.store, source, severity, title, summary, action_hint)
    else {
        return None;
    };
    if let Some(ref dir) = g.storage_dir {
        let _ = save_inbox_store(dir, &g.store);
    }
    Some(entry)
}

pub fn mark_global_inbox_read(id: u64) -> Option<InboxEntry> {
    let mut g = global_inbox_slot().lock().unwrap_or_else(|e| e.into_inner());
    let item = g.store.items.iter_mut().find(|i| i.id == id)?;
    item.read = true;
    let out = item.clone();
    if let Some(ref dir) = g.storage_dir {
        let _ = save_inbox_store(dir, &g.store);
    }
    Some(out)
}

pub fn mark_all_global_inbox_read() -> usize {
    let mut g = global_inbox_slot().lock().unwrap_or_else(|e| e.into_inner());
    let mut changed = 0usize;
    for item in &mut g.store.items {
        if !item.read {
            item.read = true;
            changed += 1;
        }
    }
    if changed > 0 {
        if let Some(ref dir) = g.storage_dir {
            let _ = save_inbox_store(dir, &g.store);
        }
    }
    changed
}

pub fn toggle_global_inbox_pin(id: u64) -> Option<InboxEntry> {
    let mut g = global_inbox_slot().lock().unwrap_or_else(|e| e.into_inner());
    let item = g.store.items.iter_mut().find(|i| i.id == id)?;
    item.pinned = !item.pinned;
    let out = item.clone();
    if let Some(ref dir) = g.storage_dir {
        let _ = save_inbox_store(dir, &g.store);
    }
    Some(out)
}

// === Digest, Markdown Export, JSON Status, and Sakura Balloon Hub ===

pub fn build_inbox_digest(store: &InboxStoreData, lang: UiLang) -> InboxDigest {
    let total_count = store.items.len();
    let mut unread_count = 0usize;
    let mut pending_count = 0usize;
    let mut unread_pending_count = 0usize;
    let mut unread_completed_count = 0usize;
    let mut unread_error_count = 0usize;
    let mut pinned_count = 0usize;

    for item in &store.items {
        if item.pinned {
            pinned_count += 1;
        }
        if item.severity == InboxSeverity::PendingApproval {
            pending_count += 1;
        }
        if !item.read {
            unread_count += 1;
            match item.severity {
                InboxSeverity::PendingApproval => unread_pending_count += 1,
                InboxSeverity::Completed => unread_completed_count += 1,
                InboxSeverity::Error => unread_error_count += 1,
                InboxSeverity::Info => {}
            }
        }
    }

    let mut ranked: Vec<&InboxEntry> = store
        .items
        .iter()
        .filter(|i| !i.read || i.pinned)
        .collect();
    if ranked.is_empty() {
        ranked = store.items.iter().collect();
    }
    ranked.sort_by(|a, b| {
        a.read
            .cmp(&b.read)
            .then_with(|| a.severity.priority().cmp(&b.severity.priority()))
            .then_with(|| b.pinned.cmp(&a.pinned))
            .then_with(|| b.id.cmp(&a.id))
    });
    let highlights: Vec<InboxEntry> = ranked.into_iter().take(5).cloned().collect();

    let headline = if unread_count == 0 {
        match lang {
            UiLang::Ko => format!("미확인 위임 알림 0건 (누적 {total_count}건 · 핀 {pinned_count}건)"),
            UiLang::Ja => format!("未確認の委任通知 0件（累計 {total_count}件・ピン {pinned_count}件）"),
            UiLang::En => format!("0 unread delegation alerts ({total_count} total · {pinned_count} pinned)"),
        }
    } else {
        match lang {
            UiLang::Ko => format!(
                "미확인 {unread_count}건 · 승인대기 {unread_pending_count} · 완료 {unread_completed_count} · 오류 {unread_error_count}"
            ),
            UiLang::Ja => format!(
                "未確認 {unread_count}件・承認待ち {unread_pending_count}・完了 {unread_completed_count}・エラー {unread_error_count}"
            ),
            UiLang::En => format!(
                "{unread_count} unread · {unread_pending_count} pending · {unread_completed_count} done · {unread_error_count} errors"
            ),
        }
    };

    let markdown = export_inbox_digest_markdown_parts(
        &headline,
        total_count,
        unread_count,
        unread_pending_count,
        unread_completed_count,
        unread_error_count,
        &highlights,
        lang,
    );

    InboxDigest {
        total_count,
        unread_count,
        pending_count,
        unread_pending_count,
        unread_completed_count,
        unread_error_count,
        pinned_count,
        headline,
        highlights,
        markdown,
    }
}

#[allow(clippy::too_many_arguments)]
fn export_inbox_digest_markdown_parts(
    headline: &str,
    total_count: usize,
    unread_count: usize,
    unread_pending_count: usize,
    unread_completed_count: usize,
    unread_error_count: usize,
    highlights: &[InboxEntry],
    lang: UiLang,
) -> String {
    let mut md = String::new();
    match lang {
        UiLang::Ko => {
            md.push_str("# NanikaAi 위임 알림 다이제스트\n\n");
            md.push_str(&format!("- 요약: {headline}\n"));
            md.push_str(&format!(
                "- 집계: 전체 {total_count}건 / 미확인 {unread_count}건 (승인대기 {unread_pending_count}, 완료 {unread_completed_count}, 오류 {unread_error_count})\n\n"
            ));
        }
        UiLang::Ja => {
            md.push_str("# NanikaAi 委任通知ダイジェスト\n\n");
            md.push_str(&format!("- 要約: {headline}\n"));
            md.push_str(&format!(
                "- 集計: 全{total_count}件 / 未確認{unread_count}件（承認待ち {unread_pending_count}, 完了 {unread_completed_count}, エラー {unread_error_count}）\n\n"
            ));
        }
        UiLang::En => {
            md.push_str("# NanikaAi Delegation Notification Digest\n\n");
            md.push_str(&format!("- Summary: {headline}\n"));
            md.push_str(&format!(
                "- Counts: {total_count} total / {unread_count} unread ({unread_pending_count} pending, {unread_completed_count} done, {unread_error_count} errors)\n\n"
            ));
        }
    }
    if highlights.is_empty() {
        let empty = match lang {
            UiLang::Ko => "_기록된 위임 알림이 없습니다._\n",
            UiLang::Ja => "_記録された委任通知はありません。_\n",
            UiLang::En => "_No delegation notifications recorded yet._\n",
        };
        md.push_str(empty);
    } else {
        for item in highlights {
            let mark = if item.read { "x" } else { " " };
            let pin = if item.pinned { " 📌" } else { "" };
            let hint = if item.action_hint.is_empty() {
                String::new()
            } else {
                format!(" (`{}`)", item.action_hint)
            };
            md.push_str(&format!(
                "- [{mark}] **#{} [{} · {}]** {}{} ({})\n  - {}{}\n",
                item.id,
                item.severity.badge(lang),
                item.source.label(lang),
                item.title,
                pin,
                item.created_at,
                item.summary,
                hint,
            ));
        }
    }
    md
}

pub fn export_inbox_digest_markdown(store: &InboxStoreData, lang: UiLang) -> String {
    build_inbox_digest(store, lang).markdown
}

pub fn inbox_status_json(store: &InboxStoreData, filter: InboxFilter, lang: UiLang) -> Value {
    let digest = build_inbox_digest(store, lang);
    let filtered: Vec<&InboxEntry> = store.items.iter().filter(|i| filter.matches(i)).collect();
    json!({
        "filter": filter.as_str(),
        "total_count": digest.total_count,
        "unread_count": digest.unread_count,
        "pending_count": digest.pending_count,
        "unread_pending_count": digest.unread_pending_count,
        "unread_completed_count": digest.unread_completed_count,
        "unread_error_count": digest.unread_error_count,
        "pinned_count": digest.pinned_count,
        "max_items": MAX_INBOX_ITEMS,
        "headline": digest.headline,
        "digest_markdown": digest.markdown,
        "highlights": digest.highlights,
        "items": filtered,
    })
}

/// Compact zero-scroll Sakura balloon hub for the Delegation Notification Inbox (`SPEC-AGT-08`).
/// Guarantees zero `\n` between `\q[...]` tags and zero `U+2715`/`U+2717` glyphs.
pub fn build_inbox_hub_script(
    store: &InboxStoreData,
    filter: InboxFilter,
    lang: UiLang,
) -> String {
    let digest = build_inbox_digest(store, lang);
    let filtered: Vec<&InboxEntry> = store
        .items
        .iter()
        .filter(|i| filter.matches(i))
        .take(2)
        .collect();

    let mut out = String::from("\\_q\\0\\s[0]");
    match lang {
        UiLang::Ko => {
            out.push_str(&format!(
                "📥 위임 인박스 (미확인 {} · 승인 {})\\n",
                digest.unread_count,
                digest.unread_pending_count
            ));
        }
        UiLang::Ja => {
            out.push_str(&format!(
                "📥 委任インボックス (未確認 {}・承認 {})\\n",
                digest.unread_count,
                digest.unread_pending_count
            ));
        }
        UiLang::En => {
            out.push_str(&format!(
                "📥 Delegation Inbox ({} unread)\\n",
                digest.unread_count
            ));
        }
    }

    if filtered.is_empty() {
        let empty_line = match lang {
            UiLang::Ko => "• 알림 없음 (루틴·칠판·폴더·MCP 자동 수집)\\n",
            UiLang::Ja => "• 通知なし（ルーチン・黒板・整理を自動集約）\\n",
            UiLang::En => "• Inbox clear (routines, board, folder & MCP)\\n",
        };
        out.push_str(empty_line);
    } else {
        for item in &filtered {
            let dot = if item.read { "○" } else { "●" };
            let line = format!(
                "{} [{}] {}",
                dot,
                item.severity.badge(lang),
                clean_inbox_text(&item.title, 15),
            );
            out.push_str(&escape_sakura_plain(&line));
            out.push_str("\\n");
        }
    }

    // 4 compact zero-scroll choice buttons — NEVER insert `\n` between `\q[...]` tags!
    let filter_btn = match (filter, lang) {
        (InboxFilter::Unread, UiLang::Ko) => "\\q[📋 전체 알림 보기,__inbox_filter_all__]",
        (_, UiLang::Ko) => "\\q[● 미확인만 보기,__inbox_filter_unread__]",
        (InboxFilter::Unread, UiLang::Ja) => "\\q[📋 すべて表示,__inbox_filter_all__]",
        (_, UiLang::Ja) => "\\q[● 未確認のみ,__inbox_filter_unread__]",
        (InboxFilter::Unread, UiLang::En) => "\\q[📋 Show All,__inbox_filter_all__]",
        (_, UiLang::En) => "\\q[● Unread Only,__inbox_filter_unread__]",
    };
    match lang {
        UiLang::Ko => {
            out.push_str("\\q[📥 칠판 인박스 열기,__inbox_open_board__]");
            out.push_str(filter_btn);
            if digest.unread_count > 0 {
                out.push_str("\\q[✓ 모두 읽음 처리,__inbox_mark_all_read__]");
            } else {
                out.push_str("\\q[⏳ 승인대기 필터,__inbox_filter_pending__]");
            }
            out.push_str("\\q[📄 다이제스트 복사,__inbox_copy_digest__]");
            out.push_str("\\_q\\1\\s[10]끝난 위임 결과를 한눈에 모아 볼 수 있어!\\e");
        }
        UiLang::Ja => {
            out.push_str("\\q[📥 黒板インボックスを開く,__inbox_open_board__]");
            out.push_str(filter_btn);
            if digest.unread_count > 0 {
                out.push_str("\\q[✓ すべて既読にする,__inbox_mark_all_read__]");
            } else {
                out.push_str("\\q[⏳ 承認待ちのみ,__inbox_filter_pending__]");
            }
            out.push_str("\\q[📄 要約コピー,__inbox_copy_digest__]");
            out.push_str("\\_q\\1\\s[10]裏で終わった委任結果をまとめて確認できるよ！\\e");
        }
        UiLang::En => {
            out.push_str("\\q[📥 Open Chalkboard Inbox,__inbox_open_board__]");
            out.push_str(filter_btn);
            if digest.unread_count > 0 {
                out.push_str("\\q[✓ Mark All Read,__inbox_mark_all_read__]");
            } else {
                out.push_str("\\q[⏳ Pending Filter,__inbox_filter_pending__]");
            }
            out.push_str("\\q[📄 Copy Digest,__inbox_copy_digest__]");
            out.push_str("\\_q\\1\\s[10]All background delegation alerts in one calm inbox!\\e");
        }
    }
    out
}

pub fn build_inbox_digest_balloon_script(store: &InboxStoreData, lang: UiLang) -> String {
    let digest = build_inbox_digest(store, lang);
    let mut out = String::from("\\_q\\0\\s[0]");
    let hdr = match lang {
        UiLang::Ko => format!("📨 미확인 위임 다이제스트 ({}건)\\n", digest.unread_count),
        UiLang::Ja => format!("📨 未確認委任ダイジェスト（{}件）\\n", digest.unread_count),
        UiLang::En => format!("📨 Unread Delegation Digest ({})\\n", digest.unread_count),
    };
    out.push_str(&hdr);
    out.push_str(&escape_sakura_plain(&digest.headline));
    out.push_str("\\n");
    for item in digest.highlights.iter().take(4) {
        let line = format!(
            "• #{} [{}] {}: {}",
            item.id,
            item.severity.badge(lang),
            clean_inbox_text(&item.title, 26),
            clean_inbox_text(&item.summary, 32),
        );
        out.push_str(&escape_sakura_plain(&line));
        out.push_str("\\n");
    }
    match lang {
        UiLang::Ko => {
            out.push_str("\\q[📥 칠판 인박스,__inbox_open_board__]");
            out.push_str("\\q[✓ 모두 읽음,__inbox_mark_all_read__]");
            out.push_str("\\q[📄 다이제스트 복사,__inbox_copy_digest__]");
            out.push_str("\\_q\\1\\s[10]중요한 승인 대기부터 먼저 정리해 뒀어!\\e");
        }
        UiLang::Ja => {
            out.push_str("\\q[📥 黒板インボックス,__inbox_open_board__]");
            out.push_str("\\q[✓ すべて既読,__inbox_mark_all_read__]");
            out.push_str("\\q[📄 要約コピー,__inbox_copy_digest__]");
            out.push_str("\\_q\\1\\s[10]承認待ちから優先してまとめておいたよ！\\e");
        }
        UiLang::En => {
            out.push_str("\\q[📥 Chalkboard Inbox,__inbox_open_board__]");
            out.push_str("\\q[✓ Mark All Read,__inbox_mark_all_read__]");
            out.push_str("\\q[📄 Copy Digest,__inbox_copy_digest__]");
            out.push_str("\\_q\\1\\s[10]Prioritized pending approvals and errors first!\\e");
        }
    }
    out
}

/// Deterministic in-memory sample inbox used for `--smoke-test` proof screenshots.
pub fn demo_inbox_store(lang: UiLang) -> InboxStoreData {
    match lang {
        UiLang::Ko => InboxStoreData {
            next_id: 6,
            items: vec![
                InboxEntry {
                    id: 5,
                    created_at: "01-01 09:05".to_string(),
                    source: InboxSource::Organizer,
                    severity: InboxSeverity::PendingApproval,
                    title: "Downloads 정리 드라이런 12건 대기".to_string(),
                    summary: "Docs 5 · Images 4 · Notes 3 (Undo 가능)".to_string(),
                    action_hint: "/do risk".to_string(),
                    read: false,
                    pinned: true,
                },
                InboxEntry {
                    id: 4,
                    created_at: "01-01 09:00".to_string(),
                    source: InboxSource::Routine,
                    severity: InboxSeverity::Completed,
                    title: "예약 루틴 · 아침 일정/메모 브리핑 완료".to_string(),
                    summary: "일정 2건 · 미완료 메모 3건 · 포모도로 목표 동기화 완료".to_string(),
                    action_hint: "/brief".to_string(),
                    read: false,
                    pinned: false,
                },
                InboxEntry {
                    id: 3,
                    created_at: "01-01 08:42".to_string(),
                    source: InboxSource::Mcp,
                    severity: InboxSeverity::Error,
                    title: "로컬 MCP 호출 차단 · local-notes/sync".to_string(),
                    summary: "시크릿 패턴 [REDACTED] 감지 및 미등록 엔드포인트 차단".to_string(),
                    action_hint: "/policy".to_string(),
                    read: false,
                    pinned: false,
                },
                InboxEntry {
                    id: 2,
                    created_at: "01-01 08:30".to_string(),
                    source: InboxSource::Mission,
                    severity: InboxSeverity::Completed,
                    title: "지식 폴더 로컬 RAG 인덱스 점검 완료".to_string(),
                    summary: "변경 문서 4건 갱신 · 인용 검색 준비 완료 (0.18초)".to_string(),
                    action_hint: "/do history".to_string(),
                    read: true,
                    pinned: false,
                },
            ],
        },
        UiLang::Ja => InboxStoreData {
            next_id: 5,
            items: vec![
                InboxEntry {
                    id: 4,
                    created_at: "01-01 09:05".to_string(),
                    source: InboxSource::Organizer,
                    severity: InboxSeverity::PendingApproval,
                    title: "Downloads フォルダ整理ドライラン12件待機".to_string(),
                    summary: "Documents 5・Images 4・Notes 3（Undo復元可・黒板1クリック承認）".to_string(),
                    action_hint: "/do risk".to_string(),
                    read: false,
                    pinned: true,
                },
                InboxEntry {
                    id: 3,
                    created_at: "01-01 09:00".to_string(),
                    source: InboxSource::Routine,
                    severity: InboxSeverity::Completed,
                    title: "予約ルーチン・朝ブリーフィング完了".to_string(),
                    summary: "予定2件・未完了メモ3件を同期しました".to_string(),
                    action_hint: "/brief".to_string(),
                    read: false,
                    pinned: false,
                },
            ],
        },
        UiLang::En => InboxStoreData {
            next_id: 5,
            items: vec![
                InboxEntry {
                    id: 4,
                    created_at: "01-01 09:05".to_string(),
                    source: InboxSource::Organizer,
                    severity: InboxSeverity::PendingApproval,
                    title: "Downloads folder dry-run ready (12 files)".to_string(),
                    summary: "Documents 5 · Images 4 · Notes 3 (Undo supported · 1-click approve)".to_string(),
                    action_hint: "/do risk".to_string(),
                    read: false,
                    pinned: true,
                },
                InboxEntry {
                    id: 3,
                    created_at: "01-01 09:00".to_string(),
                    source: InboxSource::Routine,
                    severity: InboxSeverity::Completed,
                    title: "Scheduled Routine · Morning Briefing done".to_string(),
                    summary: "2 events · 3 open memos synced cleanly".to_string(),
                    action_hint: "/brief".to_string(),
                    read: false,
                    pinned: false,
                },
            ],
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inbox_push_redacts_secrets_and_persists_roundtrip() {
        let tmp = std::env::temp_dir().join(format!(
            "nanikaai_inbox_test_{}_{}",
            std::process::id(),
            Local::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).expect("create temp dir");

        let fake_tok = ["ghp", "_1234567890abcdef1234567890abcdef1234"].concat();
        let entry = push_inbox_item(
            &tmp,
            InboxSource::Mcp,
            InboxSeverity::Error,
            &format!("MCP call failed with {fake_tok}"),
            &format!("Bearer {fake_tok} blocked"),
            "/policy",
            true,
        )
        .expect("push ok");

        assert_eq!(entry.id, 1);
        assert!(!entry.title.contains(&fake_tok));
        assert!(!entry.summary.contains(&fake_tok));
        assert!(entry.title.contains("[REDACTED") || entry.summary.contains("[REDACTED"));
        assert!(!entry.read);

        let loaded = load_inbox_store(&tmp);
        assert_eq!(loaded.items.len(), 1);
        assert_eq!(loaded.items[0].id, 1);

        let pinned = toggle_inbox_pin(&tmp, 1, true).expect("pin");
        assert!(pinned.pinned);

        let read_entry = mark_inbox_read(&tmp, 1, true, true).expect("mark read");
        assert!(read_entry.read);

        // clear_read must keep pinned item
        let cleared = clear_inbox_items(&tmp, false, true).expect("clear read");
        assert_eq!(cleared, 0);
        assert_eq!(load_inbox_store(&tmp).items.len(), 1);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn inbox_retention_cap_preserves_pinned_and_digest_prioritizes_pending() {
        let mut store = InboxStoreData::default();
        let e1 = push_entry_in_store(
            &mut store,
            InboxSource::Routine,
            InboxSeverity::Completed,
            "Pinned routine",
            "Always keep me",
            "/routines",
        )
        .expect("push 1");
        store.items[0].pinned = true;

        for idx in 0..70 {
            let _ = push_entry_in_store(
                &mut store,
                InboxSource::Mission,
                InboxSeverity::Info,
                &format!("Mission #{idx}"),
                "Routine info",
                "/do",
            )
            .expect("push loop");
            store.items[0].read = true;
        }
        let _ = push_entry_in_store(
            &mut store,
            InboxSource::Organizer,
            InboxSeverity::PendingApproval,
            "Approve Downloads cleanup",
            "5 files waiting",
            "/do risk",
        )
        .expect("push pending");

        assert_eq!(store.items.len(), MAX_INBOX_ITEMS);
        assert!(
            store.items.iter().any(|i| i.id == e1.id && i.pinned),
            "pinned item must survive retention cap"
        );

        let digest = build_inbox_digest(&store, UiLang::Ko);
        assert_eq!(digest.unread_pending_count, 1);
        assert_eq!(digest.highlights[0].severity, InboxSeverity::PendingApproval);
        assert!(digest.markdown.contains("Approve Downloads cleanup"));

        let hub = build_inbox_hub_script(&store, InboxFilter::All, UiLang::Ko);
        assert!(!hub.contains("\\q[") || !hub.contains("]\\n\\q["));
        assert!(!hub.contains('\u{2715}') && !hub.contains('\u{2717}'));
    }
}
