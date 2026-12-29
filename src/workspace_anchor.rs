//! ローカルワークスペース コンテキストアンカー＆プロジェクトピン固定ハブ（`SPEC-AI-12`）。
//!
//! 100% Safe Rust・完全オフライン対応・外部プロセス起動ゼロ。
//! よく作業するローカル Git / 文書プロジェクトフォルダを最大 16 件まで
//! コンテキストアンカーとして `<config_dir>/workspace_anchors.json` へ原子保存し、
//! 安全ファイル I/O のみで Git ブランチ・技術スタック・ファイル数を自動検出する。
//!
//! - 機密ディレクトリ（`.ssh`/`.aws`/`.gnupg`/`.env`/OS システムルート等）および
//!   シークレット文字列を含むメモ・タグは事前遮断（HTTP 400）する。
//! - UI / Markdown / MCP リソースではホームパスを `~` 短縮した `display_path` のみ露出し、
//!   生 OS ユーザー名パスを外部へ漏洩しない。
//! - アクティブアンカーの要約を AI システムプロンプト（`<untrusted_data>` 隔離）へ自動注入し、
//!   オフライン RAG 索引・フォルダ整理ドライランとも 1 クリック連携する。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::agent_secretary::redact_agent_secrets;
use crate::config_store;
use crate::folder_organizer::validate_safe_organizer_dir;
use crate::i18n::UiLang;
use crate::memory_vault::contains_blocked_secret;
use crate::morning_briefing::escape_sakura_plain;

/// 永続化ファイル名（`<config_dir>/workspace_anchors.json`）。
pub const WORKSPACE_ANCHORS_FILENAME: &str = "workspace_anchors.json";
/// ピン留め可能な最大ワークスペース数。
pub const MAX_WORKSPACE_ANCHORS: usize = 16;
/// ワークスペース表示名の最大文字数。
pub const MAX_WORKSPACE_NAME_CHARS: usize = 64;
/// コンテキストメモの最大文字数。
pub const MAX_WORKSPACE_NOTE_CHARS: usize = 280;
/// タグ最大件数。
pub const MAX_WORKSPACE_TAGS: usize = 6;
/// 軽量ファイル走査の上限（3 秒 SLA・ミリ秒応答厳守）。
const MAX_SCAN_DEPTH: usize = 2;
const MAX_SCAN_ENTRIES: usize = 400;

/// 1 件のローカルワークスペース コンテキストアンカー。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceAnchor {
    pub id: String,
    pub name: String,
    pub path: String,
    pub display_path: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub git_branch: Option<String>,
    #[serde(default)]
    pub tech_stack: Vec<String>,
    #[serde(default)]
    pub file_count: usize,
    #[serde(default)]
    pub doc_count: usize,
    #[serde(default)]
    pub pinned_at: String,
    #[serde(default)]
    pub last_used_at: String,
}

/// `<config_dir>/workspace_anchors.json` の永続化スキーマ。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceAnchorStore {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub active_id: Option<String>,
    #[serde(default)]
    pub anchors: Vec<WorkspaceAnchor>,
}

fn default_schema_version() -> u32 {
    1
}

impl Default for WorkspaceAnchorStore {
    fn default() -> Self {
        Self {
            schema_version: 1,
            active_id: None,
            anchors: Vec::new(),
        }
    }
}

/// 読み出し・UI 描画用のワークスペーススナップショット。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSnapshot {
    pub active_id: Option<String>,
    pub active: Option<WorkspaceAnchor>,
    pub anchors: Vec<WorkspaceAnchor>,
    pub max_anchors: usize,
    pub rag_linked_ids: Vec<String>,
    pub storage_file: String,
}

fn now_iso_utc() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let out: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{out}…")
    } else {
        out
    }
}

fn sanitize_slug(raw: &str) -> String {
    let mut slug = String::with_capacity(32);
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if (ch == '-' || ch == '_' || ch == ' ' || ch == '.') && !prev_dash && !slug.is_empty()
        {
            slug.push('-');
            prev_dash = true;
        }
        if slug.len() >= 36 {
            break;
        }
    }
    let trimmed = slug.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "workspace".to_string()
    } else {
        trimmed
    }
}

/// ホームディレクトリ先頭を `~` に置換し、OS ユーザー名を隠した表示パスを生成する。
pub fn to_privacy_display_path(path: &Path) -> String {
    let norm = path.to_string_lossy().replace('\\', "/");
    if let Ok(home_canon) = fs::canonicalize(config_store::user_home_dir()) {
        let home_norm = home_canon.to_string_lossy().replace('\\', "/");
        if norm == home_norm {
            return "~".to_string();
        }
        if let Some(rest) = norm.strip_prefix(&format!("{home_norm}/")) {
            return format!("~/{rest}");
        }
    }
    let home_raw = config_store::user_home_dir()
        .to_string_lossy()
        .replace('\\', "/");
    if !home_raw.is_empty() {
        if let Some(rest) = norm.strip_prefix(&format!("{home_raw}/")) {
            return format!("~/{rest}");
        }
    }
    // ユーザーホーム外でも安全に末尾 2 セグメント表示
    let segs: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();
    if segs.len() <= 2 {
        norm
    } else {
        format!("…/{}/{}", segs[segs.len() - 2], segs[segs.len() - 1])
    }
}

/// ユーザー入力パス（`~/` 展開含む）を検証し、安全な正規化ローカルディレクトリを返す。
pub fn resolve_safe_workspace_dir(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Workspace path is required.".to_string());
    }
    let candidate = if trimmed == "~" || trimmed.starts_with("~/") || trimmed.starts_with("~\\") {
        let home = config_store::user_home_dir();
        let tail = trimmed
            .trim_start_matches('~')
            .trim_start_matches(['/', '\\']);
        if tail.is_empty() {
            home
        } else {
            home.join(tail)
        }
    } else {
        PathBuf::from(trimmed)
    };

    // 追加の `.env` / 機密セグメント防御
    for comp in candidate.components() {
        let seg = comp.as_os_str().to_string_lossy().to_ascii_lowercase();
        if seg == ".env" || seg.starts_with(".env.") || seg == ".secrets" || seg == "secrets" {
            return Err(format!("Sensitive directory '{seg}' is strictly blocked."));
        }
    }

    validate_safe_organizer_dir(&candidate)
}

/// シェル起動なしで `.git/HEAD` のみ安全に読み取り Git ブランチ名（または短縮ハッシュ）を取得する。
pub fn detect_git_branch(dir: &Path) -> Option<String> {
    let git_entry = dir.join(".git");
    let head_path = if git_entry.is_dir() {
        git_entry.join("HEAD")
    } else if git_entry.is_file() {
        let raw = fs::read_to_string(&git_entry).ok()?;
        let line = raw.lines().next()?.trim();
        let rel = line.strip_prefix("gitdir:")?.trim();
        let resolved = if Path::new(rel).is_absolute() {
            PathBuf::from(rel)
        } else {
            dir.join(rel)
        };
        resolved.join("HEAD")
    } else {
        return None;
    };

    let meta = fs::metadata(&head_path).ok()?;
    if meta.len() > 2048 {
        return None;
    }
    let content = fs::read_to_string(head_path).ok()?;
    let line = content.lines().next()?.trim();
    if let Some(branch) = line.strip_prefix("ref: refs/heads/") {
        let b = branch.trim();
        if !b.is_empty() {
            return Some(truncate_chars(b, 40));
        }
    }
    if line.len() >= 7 && line.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(format!("detached@{}", &line[..7]));
    }
    None
}

/// 主要マーカーファイルからプロジェクト技術スタックを軽量検出する（最大 4 件）。
pub fn detect_tech_stack(dir: &Path) -> Vec<String> {
    let mut stack = Vec::<String>::with_capacity(4);
    let checks: &[(&[&str], &str)] = &[
        (&["Cargo.toml"], "Rust"),
        (&["pyproject.toml", "requirements.txt", "setup.py"], "Python"),
        (&["package.json", "tsconfig.json"], "Node"),
        (&["go.mod"], "Go"),
        (&["pom.xml", "build.gradle", "build.gradle.kts"], "Java"),
        (&["CMakeLists.txt", "Makefile"], "C/C++"),
        (&["Dockerfile", "docker-compose.yml", "compose.yml"], "Docker"),
        (&["README.md", "docs"], "Docs"),
    ];
    for (files, label) in checks {
        if files.iter().any(|f| dir.join(f).exists()) {
            stack.push((*label).to_string());
            if stack.len() >= 4 {
                break;
            }
        }
    }
    stack
}

fn is_ignored_scan_dir(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | "target"
            | "node_modules"
            | ".venv"
            | "venv"
            | "__pycache__"
            | "dist"
            | "build"
            | ".next"
            | ".cache"
            | ".idea"
            | ".vscode"
    )
}

fn is_doc_extension(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(ext.as_str(), "md" | "markdown" | "txt" | "rst" | "adoc" | "pdf")
}

/// 深さ上限 2・走査上限 400 件の超軽量ファイル集計（サブプロセス起動なし）。
pub fn scan_workspace_counts(dir: &Path) -> (usize, usize) {
    let mut files = 0usize;
    let mut docs = 0usize;
    let mut visited = 0usize;
    let mut queue: Vec<(PathBuf, usize)> = vec![(dir.to_path_buf(), 0)];

    while let Some((cur, depth)) = queue.pop() {
        let Ok(rd) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in rd.flatten() {
            visited += 1;
            if visited > MAX_SCAN_ENTRIES {
                return (files, docs);
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if ft.is_dir() {
                if depth < MAX_SCAN_DEPTH && !is_ignored_scan_dir(&name) && !name.starts_with('.') {
                    queue.push((entry.path(), depth + 1));
                }
            } else if ft.is_file() {
                files += 1;
                if is_doc_extension(&entry.path()) {
                    docs += 1;
                }
            }
        }
    }
    (files, docs)
}

fn refresh_anchor_metadata(anchor: &mut WorkspaceAnchor) {
    let p = Path::new(&anchor.path);
    if p.is_dir() {
        anchor.display_path = to_privacy_display_path(p);
        anchor.git_branch = detect_git_branch(p);
        anchor.tech_stack = detect_tech_stack(p);
        let (files, docs) = scan_workspace_counts(p);
        anchor.file_count = files;
        anchor.doc_count = docs;
    }
    anchor.note = redact_agent_secrets(&anchor.note);
}

pub fn store_path(config_dir: &Path) -> PathBuf {
    config_dir.join(WORKSPACE_ANCHORS_FILENAME)
}

/// `<config_dir>/workspace_anchors.json` を読み込む（破損・未作成時は空ストア）。
pub fn load_store(config_dir: &Path) -> WorkspaceAnchorStore {
    let path = store_path(config_dir);
    let Ok(raw) = fs::read_to_string(&path) else {
        return WorkspaceAnchorStore::default();
    };
    let mut store: WorkspaceAnchorStore = serde_json::from_str(&raw).unwrap_or_default();
    if store.anchors.len() > MAX_WORKSPACE_ANCHORS {
        store.anchors.truncate(MAX_WORKSPACE_ANCHORS);
    }
    for a in &mut store.anchors {
        a.note = redact_agent_secrets(&a.note);
        if a.display_path.trim().is_empty() {
            a.display_path = to_privacy_display_path(Path::new(&a.path));
        }
    }
    if let Some(ref aid) = store.active_id {
        if !store.anchors.iter().any(|a| a.id == *aid) {
            store.active_id = store.anchors.first().map(|a| a.id.clone());
        }
    } else if !store.anchors.is_empty() {
        store.active_id = store.anchors.first().map(|a| a.id.clone());
    }
    store
}

/// 原子的書き込み（`.tmp` → `rename`）でストアを永続化する。
pub fn save_store(config_dir: &Path, store: &WorkspaceAnchorStore) -> Result<(), String> {
    fs::create_dir_all(config_dir).map_err(|e| format!("Failed to create config dir: {e}"))?;
    let target = store_path(config_dir);
    let tmp = config_dir.join(format!("{WORKSPACE_ANCHORS_FILENAME}.tmp"));
    let body = serde_json::to_string_pretty(store)
        .map_err(|e| format!("Failed to serialize workspace anchors: {e}"))?;
    fs::write(&tmp, body).map_err(|e| format!("Failed to write temp workspace store: {e}"))?;
    fs::rename(&tmp, &target).map_err(|e| format!("Failed to commit workspace store: {e}"))?;
    Ok(())
}

fn validate_text_fields(name: &str, note: &str, tags: &[String]) -> Result<(), String> {
    if name.chars().count() > MAX_WORKSPACE_NAME_CHARS {
        return Err(format!(
            "Workspace name exceeds {MAX_WORKSPACE_NAME_CHARS} characters."
        ));
    }
    if note.chars().count() > MAX_WORKSPACE_NOTE_CHARS {
        return Err(format!(
            "Workspace note exceeds {MAX_WORKSPACE_NOTE_CHARS} characters."
        ));
    }
    if contains_blocked_secret(name) || contains_blocked_secret(note) {
        return Err(
            "Blocked workspace save: potential API key, token, or private key detected."
                .to_string(),
        );
    }
    for t in tags {
        if contains_blocked_secret(t) {
            return Err(
                "Blocked workspace tag: potential API key, token, or private key detected."
                    .to_string(),
            );
        }
    }
    Ok(())
}

fn unique_id(existing: &[WorkspaceAnchor], base: &str) -> String {
    if !existing.iter().any(|a| a.id == base) {
        return base.to_string();
    }
    for n in 2..=99 {
        let cand = format!("{base}-{n}");
        if !existing.iter().any(|a| a.id == cand) {
            return cand;
        }
    }
    format!("{base}-x")
}

/// ローカルプロジェクトフォルダをコンテキストアンカーとしてピン固定（既存パスは更新）する。
pub fn pin_workspace(
    config_dir: &Path,
    raw_path: &str,
    name_opt: Option<&str>,
    note_opt: Option<&str>,
    tags: &[String],
    set_active: bool,
    persist: bool,
) -> Result<WorkspaceAnchor, String> {
    let canon = resolve_safe_workspace_dir(raw_path)?;
    let canon_str = canon.to_string_lossy().to_string();
    let default_name = canon
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("workspace")
        .to_string();
    let clean_name = name_opt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&default_name)
        .to_string();
    let clean_note = note_opt.map(str::trim).unwrap_or("").to_string();
    let clean_tags: Vec<String> = tags
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .take(MAX_WORKSPACE_TAGS)
        .map(|t| truncate_chars(t, 24))
        .collect();

    validate_text_fields(&clean_name, &clean_note, &clean_tags)?;

    let mut store = load_store(config_dir);
    let now = now_iso_utc();

    if let Some(existing) = store.anchors.iter_mut().find(|a| a.path == canon_str) {
        if name_opt.map(str::trim).filter(|s| !s.is_empty()).is_some() {
            existing.name = clean_name;
        }
        if note_opt.is_some() {
            existing.note = clean_note;
        }
        if !clean_tags.is_empty() {
            existing.tags = clean_tags;
        }
        existing.last_used_at = now;
        refresh_anchor_metadata(existing);
        let updated = existing.clone();
        if set_active {
            store.active_id = Some(updated.id.clone());
        }
        if persist {
            save_store(config_dir, &store)?;
        }
        return Ok(updated);
    }

    if store.anchors.len() >= MAX_WORKSPACE_ANCHORS {
        return Err(format!(
            "Workspace anchor limit reached ({MAX_WORKSPACE_ANCHORS}). Unpin an unused workspace first."
        ));
    }

    let base_slug = sanitize_slug(&clean_name);
    let id = unique_id(&store.anchors, &base_slug);
    let mut anchor = WorkspaceAnchor {
        id: id.clone(),
        name: clean_name,
        path: canon_str,
        display_path: to_privacy_display_path(&canon),
        note: clean_note,
        tags: clean_tags,
        git_branch: None,
        tech_stack: Vec::new(),
        file_count: 0,
        doc_count: 0,
        pinned_at: now.clone(),
        last_used_at: now,
    };
    refresh_anchor_metadata(&mut anchor);
    store.anchors.push(anchor.clone());
    if set_active || store.active_id.is_none() {
        store.active_id = Some(id);
    }
    if persist {
        save_store(config_dir, &store)?;
    }
    Ok(anchor)
}

fn find_anchor_index(anchors: &[WorkspaceAnchor], id_or_name: &str) -> Option<usize> {
    let q = id_or_name.trim();
    if q.is_empty() {
        return None;
    }
    anchors
        .iter()
        .position(|a| a.id.eq_ignore_ascii_case(q))
        .or_else(|| {
            anchors
                .iter()
                .position(|a| a.name.eq_ignore_ascii_case(q))
        })
}

/// 指定 ID または名前でアクティブワークスペースを切り替える。
pub fn select_workspace(
    config_dir: &Path,
    id_or_name: &str,
    persist: bool,
) -> Result<WorkspaceAnchor, String> {
    let mut store = load_store(config_dir);
    let idx = find_anchor_index(&store.anchors, id_or_name)
        .ok_or_else(|| format!("Workspace anchor '{}' not found.", id_or_name.trim()))?;
    let now = now_iso_utc();
    store.anchors[idx].last_used_at = now;
    refresh_anchor_metadata(&mut store.anchors[idx]);
    let chosen = store.anchors[idx].clone();
    store.active_id = Some(chosen.id.clone());
    if persist {
        save_store(config_dir, &store)?;
    }
    Ok(chosen)
}

/// アクティブ（または指定）ワークスペースのコンテキストメモを更新する。
pub fn update_workspace_note(
    config_dir: &Path,
    id_or_name_opt: Option<&str>,
    note: &str,
    persist: bool,
) -> Result<WorkspaceAnchor, String> {
    let clean_note = note.trim();
    validate_text_fields("", clean_note, &[])?;
    let mut store = load_store(config_dir);
    let idx = match id_or_name_opt.map(str::trim).filter(|s| !s.is_empty()) {
        Some(q) => find_anchor_index(&store.anchors, q)
            .ok_or_else(|| format!("Workspace anchor '{q}' not found."))?,
        None => {
            let aid = store
                .active_id
                .as_deref()
                .ok_or_else(|| "No active workspace anchor pinned yet.".to_string())?;
            find_anchor_index(&store.anchors, aid)
                .ok_or_else(|| "Active workspace anchor not found.".to_string())?
        }
    };
    store.anchors[idx].note = clean_note.to_string();
    store.anchors[idx].last_used_at = now_iso_utc();
    let updated = store.anchors[idx].clone();
    if persist {
        save_store(config_dir, &store)?;
    }
    Ok(updated)
}

/// 指定ワークスペースのピン留めを解除する。
pub fn unpin_workspace(
    config_dir: &Path,
    id_or_name: &str,
    persist: bool,
) -> Result<bool, String> {
    let q = id_or_name.trim();
    if q.is_empty() {
        return Err("Workspace id or name is required to unpin.".to_string());
    }
    let mut store = load_store(config_dir);
    let Some(idx) = find_anchor_index(&store.anchors, q) else {
        return Ok(false);
    };
    let removed = store.anchors.remove(idx);
    if store.active_id.as_deref() == Some(removed.id.as_str()) {
        store.active_id = store.anchors.first().map(|a| a.id.clone());
    }
    if persist {
        save_store(config_dir, &store)?;
    }
    Ok(true)
}

/// 全ワークスペース（または指定 1 件）の Git ブランチ・スタック・ファイル数を再走査する。
pub fn rescan_workspaces(
    config_dir: &Path,
    id_or_name_opt: Option<&str>,
    persist: bool,
) -> Result<WorkspaceAnchorStore, String> {
    let mut store = load_store(config_dir);
    if let Some(q) = id_or_name_opt.map(str::trim).filter(|s| !s.is_empty()) {
        let idx = find_anchor_index(&store.anchors, q)
            .ok_or_else(|| format!("Workspace anchor '{q}' not found."))?;
        refresh_anchor_metadata(&mut store.anchors[idx]);
    } else {
        for a in &mut store.anchors {
            refresh_anchor_metadata(a);
        }
    }
    if persist {
        save_store(config_dir, &store)?;
    }
    Ok(store)
}

/// 全ワークスペースアンカーをクリアする。
pub fn clear_workspaces(config_dir: &Path, persist: bool) -> Result<usize, String> {
    let mut store = load_store(config_dir);
    let removed = store.anchors.len();
    store.anchors.clear();
    store.active_id = None;
    if persist {
        save_store(config_dir, &store)?;
    }
    Ok(removed)
}

/// 現在のスナップショットを構築する（RAG 連携済み ID 付き）。
pub fn snapshot_workspaces(
    config_dir: &Path,
    knowledge_folders: &[String],
) -> WorkspaceSnapshot {
    let store = load_store(config_dir);
    let active = store
        .active_id
        .as_deref()
        .and_then(|aid| store.anchors.iter().find(|a| a.id == aid))
        .cloned();
    let rag_linked_ids: Vec<String> = store
        .anchors
        .iter()
        .filter(|a| {
            knowledge_folders.iter().any(|kf| {
                if kf == &a.path {
                    return true;
                }
                match (fs::canonicalize(kf), fs::canonicalize(&a.path)) {
                    (Ok(c1), Ok(c2)) => c1 == c2,
                    _ => false,
                }
            })
        })
        .map(|a| a.id.clone())
        .collect();
    WorkspaceSnapshot {
        active_id: store.active_id,
        active,
        anchors: store.anchors,
        max_anchors: MAX_WORKSPACE_ANCHORS,
        rag_linked_ids,
        storage_file: WORKSPACE_ANCHORS_FILENAME.to_string(),
    }
}

/// AI システムプロンプト注入用のコンパクトなアクティブワークスペース要約（`<untrusted_data>` 内包向け）。
pub fn active_workspace_prompt_context(config_dir: &Path) -> Option<String> {
    let store = load_store(config_dir);
    let aid = store.active_id.as_deref()?;
    let active = store.anchors.iter().find(|a| a.id == aid)?;
    let branch = active
        .git_branch
        .as_deref()
        .map(|b| format!(" | git:{b}"))
        .unwrap_or_default();
    let stack = if active.tech_stack.is_empty() {
        String::new()
    } else {
        format!(" | stack:{}", active.tech_stack.join(","))
    };
    let mut text = format!(
        "active_workspace: {} ({}){}{} | files:{} (docs:{})",
        active.name, active.display_path, branch, stack, active.file_count, active.doc_count
    );
    let safe_note = redact_agent_secrets(&active.note);
    if !safe_note.trim().is_empty() {
        text.push_str(&format!("\nnote: {}", truncate_chars(safe_note.trim(), 180)));
    }
    if !active.tags.is_empty() {
        text.push_str(&format!("\ntags: {}", active.tags.join(", ")));
    }
    Some(text)
}

/// HTTP `GET /api/workspace`・MCP `nanikaai://workspace` 向け JSON。
/// `redact_abs_path=true` のときは OS ユーザー名を含む生パスを露出しない。
pub fn workspace_status_json(
    config_dir: &Path,
    knowledge_folders: &[String],
    lang: UiLang,
    redact_abs_path: bool,
) -> Value {
    let snap = snapshot_workspaces(config_dir, knowledge_folders);
    let to_item = |a: &WorkspaceAnchor| -> Value {
        let rag_linked = snap.rag_linked_ids.iter().any(|id| id == &a.id);
        let is_active = snap.active_id.as_deref() == Some(a.id.as_str());
        let folder_name = Path::new(&a.path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&a.name)
            .to_string();
        let mut obj = json!({
            "id": a.id,
            "name": a.name,
            "folder_name": folder_name,
            "display_path": a.display_path,
            "note": redact_agent_secrets(&a.note),
            "tags": a.tags,
            "git_branch": a.git_branch,
            "tech_stack": a.tech_stack,
            "file_count": a.file_count,
            "doc_count": a.doc_count,
            "rag_linked": rag_linked,
            "is_active": is_active,
            "pinned_at": a.pinned_at,
            "last_used_at": a.last_used_at,
        });
        if !redact_abs_path {
            if let Some(m) = obj.as_object_mut() {
                m.insert("path".to_string(), json!(a.path));
            }
        }
        obj
    };

    let anchors_json: Vec<Value> = snap.anchors.iter().map(to_item).collect();
    let active_json = snap.active.as_ref().map(to_item).unwrap_or(Value::Null);
    json!({
        "active_id": snap.active_id,
        "active": active_json,
        "count": snap.anchors.len(),
        "max_anchors": snap.max_anchors,
        "rag_linked_count": snap.rag_linked_ids.len(),
        "anchors": anchors_json,
        "storage_file": snap.storage_file,
        "lang": match lang {
            UiLang::Ja => "ja",
            UiLang::Ko => "ko",
            UiLang::En => "en",
        },
        "secret_guard": true,
        "sensitive_path_guard": true,
    })
}

/// GFM Markdown レポート出力（`display_path` のみ使用・シークレット自動マスク済み）。
pub fn export_workspace_markdown(snap: &WorkspaceSnapshot, lang: UiLang) -> String {
    let mut out = String::with_capacity(512);
    let active_label = snap
        .active
        .as_ref()
        .map(|a| format!("{} (`{}`)", a.name, a.display_path))
        .unwrap_or_else(|| "-".to_string());
    match lang {
        UiLang::Ko => {
            out.push_str("# NanikaAi 로컬 워크스페이스 컨텍스트 앵커\n\n");
            out.push_str(&format!(
                "- 핀 고정: **{} / {}개** · 활성 앵커: **{}** · RAG 연결: **{}개**\n\n",
                snap.anchors.len(),
                snap.max_anchors,
                active_label,
                snap.rag_linked_ids.len()
            ));
            if snap.anchors.is_empty() {
                out.push_str("_고정된 워크스페이스가 없습니다._\n");
            } else {
                out.push_str("| 이름 | 경로 | Git | 스택 | 파일(문서) | 메모 |\n| :--- | :--- | :--- | :--- | :---: | :--- |\n");
                for a in &snap.anchors {
                    let active_mark = if snap.active_id.as_deref() == Some(a.id.as_str()) {
                        "★ "
                    } else {
                        ""
                    };
                    let branch = a.git_branch.as_deref().unwrap_or("-");
                    let stack = if a.tech_stack.is_empty() {
                        "-".to_string()
                    } else {
                        a.tech_stack.join(", ")
                    };
                    let note = a.note.replace('|', "\\|").replace('\n', " ");
                    out.push_str(&format!(
                        "| {active_mark}{} | `{}` | {} | {} | {} ({}) | {} |\n",
                        a.name, a.display_path, branch, stack, a.file_count, a.doc_count, note
                    ));
                }
            }
        }
        UiLang::Ja => {
            out.push_str("# NanikaAi ローカルワークスペース アンカー一覧\n\n");
            out.push_str(&format!(
                "- ピン留め: **{} / {}件** ・ アクティブ: **{}** ・ RAG連携: **{}件**\n\n",
                snap.anchors.len(),
                snap.max_anchors,
                active_label,
                snap.rag_linked_ids.len()
            ));
            if snap.anchors.is_empty() {
                out.push_str("_ピン留めされたワークスペースはまだありません。_\n");
            } else {
                out.push_str("| 名前 | パス | Git | スタック | ファイル(文書) | メモ |\n| :--- | :--- | :--- | :--- | :---: | :--- |\n");
                for a in &snap.anchors {
                    let active_mark = if snap.active_id.as_deref() == Some(a.id.as_str()) {
                        "★ "
                    } else {
                        ""
                    };
                    let branch = a.git_branch.as_deref().unwrap_or("-");
                    let stack = if a.tech_stack.is_empty() {
                        "-".to_string()
                    } else {
                        a.tech_stack.join(", ")
                    };
                    let note = a.note.replace('|', "\\|").replace('\n', " ");
                    out.push_str(&format!(
                        "| {active_mark}{} | `{}` | {} | {} | {} ({}) | {} |\n",
                        a.name, a.display_path, branch, stack, a.file_count, a.doc_count, note
                    ));
                }
            }
        }
        UiLang::En => {
            out.push_str("# NanikaAi Local Workspace Context Anchors\n\n");
            out.push_str(&format!(
                "- Pinned: **{} / {}** · Active: **{}** · RAG Linked: **{}**\n\n",
                snap.anchors.len(),
                snap.max_anchors,
                active_label,
                snap.rag_linked_ids.len()
            ));
            if snap.anchors.is_empty() {
                out.push_str("_No workspace anchors pinned yet._\n");
            } else {
                out.push_str("| Name | Path | Git | Stack | Files (Docs) | Note |\n| :--- | :--- | :--- | :--- | :---: | :--- |\n");
                for a in &snap.anchors {
                    let active_mark = if snap.active_id.as_deref() == Some(a.id.as_str()) {
                        "★ "
                    } else {
                        ""
                    };
                    let branch = a.git_branch.as_deref().unwrap_or("-");
                    let stack = if a.tech_stack.is_empty() {
                        "-".to_string()
                    } else {
                        a.tech_stack.join(", ")
                    };
                    let note = a.note.replace('|', "\\|").replace('\n', " ");
                    out.push_str(&format!(
                        "| {active_mark}{} | `{}` | {} | {} | {} ({}) | {} |\n",
                        a.name, a.display_path, branch, stack, a.file_count, a.doc_count, note
                    ));
                }
            }
        }
    }
    redact_agent_secrets(&out)
}

/// 無スクロール・コンパクト 2 ページ吹出しハブ Sakura Script を生成する（`SPEC-AI-12`）。
///
/// 重要規約:
/// - `\q[...]` 選択肢タグの間に `\n` を入れない（縦溢れ・タイトル押し出し防止）。
/// - `U+2715` (`✕`) を絶対に使わない（`cosmic-text` 文字化け防止）。
pub fn build_workspace_hub_script_from_snapshot(
    snap: &WorkspaceSnapshot,
    page: usize,
    lang: UiLang,
) -> String {
    let total = snap.anchors.len();
    let max_a = snap.max_anchors;
    let mut out = String::with_capacity(512);
    out.push_str("\\_q\\0\\s[5]");

    if page == 0 {
        match lang {
            UiLang::Ko => {
                out.push_str(&format!("📌 워크스페이스 앵커 ({total}/{max_a})\\n"));
                if let Some(ref act) = snap.active {
                    let name = escape_sakura_plain(&truncate_chars(&act.name, 14));
                    let branch = act
                        .git_branch
                        .as_deref()
                        .map(|b| format!(" [{}]", escape_sakura_plain(&truncate_chars(b, 10))))
                        .unwrap_or_default();
                    let stack = if act.tech_stack.is_empty() {
                        "Docs".to_string()
                    } else {
                        escape_sakura_plain(&act.tech_stack.iter().take(2).cloned().collect::<Vec<_>>().join("·"))
                    };
                    let rag_badge = if snap.rag_linked_ids.iter().any(|id| id == &act.id) {
                        "RAG✓"
                    } else {
                        "RAG-"
                    };
                    let note_or_path = if !act.note.trim().is_empty() {
                        escape_sakura_plain(&truncate_chars(act.note.trim(), 24))
                    } else {
                        escape_sakura_plain(&truncate_chars(&act.display_path, 24))
                    };
                    out.push_str(&format!("★ {name}{branch} · {stack} ({rag_badge})\\n"));
                    out.push_str(&format!("• {note_or_path} ({}파일)", act.file_count));
                    out.push_str(
                        "\\q[📁 목록·전환,__workspace_list__]\\q[🔎 RAG 연결,__workspace_rag_link__]\\q[🗂 폴더정리,__workspace_organize_active__]",
                    );
                } else {
                    out.push_str("• 고정된 프로젝트 없음 (AI 대화·RAG 기본 맥락)\\n");
                    out.push_str("• 추가: /workspace pin <경로> [이름]");
                    out.push_str(
                        "\\q[📌 현재폴더 핀,__workspace_pin_cwd__]\\q[📋 MD 복사,__workspace_export_md__]\\q[🧠 기억함,__memory_hub__]",
                    );
                }
            }
            UiLang::Ja => {
                out.push_str(&format!("📌 ワークスペース ({total}/{max_a})\\n"));
                if let Some(ref act) = snap.active {
                    let name = escape_sakura_plain(&truncate_chars(&act.name, 14));
                    let branch = act
                        .git_branch
                        .as_deref()
                        .map(|b| format!(" [{}]", escape_sakura_plain(&truncate_chars(b, 10))))
                        .unwrap_or_default();
                    let stack = if act.tech_stack.is_empty() {
                        "Docs".to_string()
                    } else {
                        escape_sakura_plain(&act.tech_stack.iter().take(2).cloned().collect::<Vec<_>>().join("・"))
                    };
                    let rag_badge = if snap.rag_linked_ids.iter().any(|id| id == &act.id) {
                        "RAG✓"
                    } else {
                        "RAG-"
                    };
                    let note_or_path = if !act.note.trim().is_empty() {
                        escape_sakura_plain(&truncate_chars(act.note.trim(), 22))
                    } else {
                        escape_sakura_plain(&truncate_chars(&act.display_path, 22))
                    };
                    out.push_str(&format!("★ {name}{branch}・{stack} ({rag_badge})\\n"));
                    out.push_str(&format!("• {note_or_path} ({}件)", act.file_count));
                    out.push_str(
                        "\\q[📁 一覧・切替,__workspace_list__]\\q[🔎 RAG連携,__workspace_rag_link__]\\q[🗂 フォルダ整理,__workspace_organize_active__]",
                    );
                } else {
                    out.push_str("• ピン留め未登録（AI会話・RAGの既定文脈）\\n");
                    out.push_str("• 追加: /workspace pin <パス> [名前]");
                    out.push_str(
                        "\\q[📌 現在フォルダ,__workspace_pin_cwd__]\\q[📋 MD複製,__workspace_export_md__]\\q[🧠 記憶箱,__memory_hub__]",
                    );
                }
            }
            UiLang::En => {
                out.push_str(&format!("📌 Workspace Anchors ({total}/{max_a})\\n"));
                if let Some(ref act) = snap.active {
                    let name = escape_sakura_plain(&truncate_chars(&act.name, 15));
                    let branch = act
                        .git_branch
                        .as_deref()
                        .map(|b| format!(" [{}]", escape_sakura_plain(&truncate_chars(b, 10))))
                        .unwrap_or_default();
                    let stack = if act.tech_stack.is_empty() {
                        "Docs".to_string()
                    } else {
                        escape_sakura_plain(&act.tech_stack.iter().take(2).cloned().collect::<Vec<_>>().join("·"))
                    };
                    let rag_badge = if snap.rag_linked_ids.iter().any(|id| id == &act.id) {
                        "RAG✓"
                    } else {
                        "RAG-"
                    };
                    let note_or_path = if !act.note.trim().is_empty() {
                        escape_sakura_plain(&truncate_chars(act.note.trim(), 26))
                    } else {
                        escape_sakura_plain(&truncate_chars(&act.display_path, 26))
                    };
                    out.push_str(&format!("★ {name}{branch} · {stack} ({rag_badge})\\n"));
                    out.push_str(&format!("• {note_or_path} ({} files)", act.file_count));
                    out.push_str(
                        "\\q[📁 Switch,__workspace_list__]\\q[🔎 Link RAG,__workspace_rag_link__]\\q[🗂 Organize,__workspace_organize_active__]",
                    );
                } else {
                    out.push_str("• No pinned project yet (AI chat & RAG anchor)\\n");
                    out.push_str("• Add: /workspace pin <path> [name]");
                    out.push_str(
                        "\\q[📌 Pin Current,__workspace_pin_cwd__]\\q[📋 Copy MD,__workspace_export_md__]\\q[🧠 Memory,__memory_hub__]",
                    );
                }
            }
        }
    } else {
        // Page 1: Pinned workspace list & 1-click switcher
        match lang {
            UiLang::Ko => {
                out.push_str(&format!("📁 고정 프로젝트 목록 ({total}/{max_a})\\n"));
                if snap.anchors.is_empty() {
                    out.push_str("• 등록된 앵커 없음 · /workspace pin <경로>");
                } else {
                    for (i, a) in snap.anchors.iter().take(2).enumerate() {
                        let mark = if snap.active_id.as_deref() == Some(a.id.as_str()) {
                            "★"
                        } else {
                            "•"
                        };
                        let n = escape_sakura_plain(&truncate_chars(&a.name, 11));
                        let p = escape_sakura_plain(&truncate_chars(&a.display_path, 16));
                        if i == 0 && snap.anchors.len() > 1 {
                            out.push_str(&format!("{mark} {n} ({p})\\n"));
                        } else {
                            out.push_str(&format!("{mark} {n} ({p})"));
                        }
                    }
                }
                if let Some(other) = snap
                    .anchors
                    .iter()
                    .find(|a| snap.active_id.as_deref() != Some(a.id.as_str()))
                {
                    let lbl = escape_sakura_plain(&truncate_chars(&other.name, 10));
                    out.push_str(&format!("\\q[🔀 {lbl},__workspace_select_{}__]", other.id));
                } else {
                    out.push_str("\\q[🔄 재스캔,__workspace_scan__]");
                }
                out.push_str(
                    "\\q[📋 MD 복사,__workspace_export_md__]\\q[← 활성 앵커,__workspace_hub__]",
                );
            }
            UiLang::Ja => {
                out.push_str(&format!("📁 ピン留め一覧 ({total}/{max_a})\\n"));
                if snap.anchors.is_empty() {
                    out.push_str("• 未登録・/workspace pin <パス>");
                } else {
                    for (i, a) in snap.anchors.iter().take(2).enumerate() {
                        let mark = if snap.active_id.as_deref() == Some(a.id.as_str()) {
                            "★"
                        } else {
                            "•"
                        };
                        let n = escape_sakura_plain(&truncate_chars(&a.name, 11));
                        let p = escape_sakura_plain(&truncate_chars(&a.display_path, 15));
                        if i == 0 && snap.anchors.len() > 1 {
                            out.push_str(&format!("{mark} {n} ({p})\\n"));
                        } else {
                            out.push_str(&format!("{mark} {n} ({p})"));
                        }
                    }
                }
                if let Some(other) = snap
                    .anchors
                    .iter()
                    .find(|a| snap.active_id.as_deref() != Some(a.id.as_str()))
                {
                    let lbl = escape_sakura_plain(&truncate_chars(&other.name, 10));
                    out.push_str(&format!("\\q[🔀 {lbl},__workspace_select_{}__]", other.id));
                } else {
                    out.push_str("\\q[🔄 再走査,__workspace_scan__]");
                }
                out.push_str(
                    "\\q[📋 MD複製,__workspace_export_md__]\\q[← アクティブ,__workspace_hub__]",
                );
            }
            UiLang::En => {
                out.push_str(&format!("📁 Pinned Projects ({total}/{max_a})\\n"));
                if snap.anchors.is_empty() {
                    out.push_str("• None yet · /workspace pin <path>");
                } else {
                    for (i, a) in snap.anchors.iter().take(2).enumerate() {
                        let mark = if snap.active_id.as_deref() == Some(a.id.as_str()) {
                            "★"
                        } else {
                            "•"
                        };
                        let n = escape_sakura_plain(&truncate_chars(&a.name, 12));
                        let p = escape_sakura_plain(&truncate_chars(&a.display_path, 17));
                        if i == 0 && snap.anchors.len() > 1 {
                            out.push_str(&format!("{mark} {n} ({p})\\n"));
                        } else {
                            out.push_str(&format!("{mark} {n} ({p})"));
                        }
                    }
                }
                if let Some(other) = snap
                    .anchors
                    .iter()
                    .find(|a| snap.active_id.as_deref() != Some(a.id.as_str()))
                {
                    let lbl = escape_sakura_plain(&truncate_chars(&other.name, 10));
                    out.push_str(&format!("\\q[🔀 {lbl},__workspace_select_{}__]", other.id));
                } else {
                    out.push_str("\\q[🔄 Rescan,__workspace_scan__]");
                }
                out.push_str(
                    "\\q[📋 Copy MD,__workspace_export_md__]\\q[← Active,__workspace_hub__]",
                );
            }
        }
    }
    out.push_str("\\_q\\e");
    out
}

pub fn build_workspace_hub_script(
    config_dir: &Path,
    knowledge_folders: &[String],
    page: usize,
    lang: UiLang,
) -> String {
    let snap = snapshot_workspaces(config_dir, knowledge_folders);
    build_workspace_hub_script_from_snapshot(&snap, page, lang)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir_case(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "nanikaai_ws_test_{}_{}",
            label,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn pin_select_note_unpin_and_git_stack_detection() {
        let root = temp_dir_case("lifecycle");
        let cfg = root.join("cfg");
        let proj = root.join("alpha-app");
        fs::create_dir_all(proj.join(".git")).unwrap();
        fs::write(proj.join(".git/HEAD"), "ref: refs/heads/feat/anchor\n").unwrap();
        fs::write(proj.join("Cargo.toml"), "[package]\nname=\"alpha\"\n").unwrap();
        fs::write(proj.join("README.md"), "# Alpha\n").unwrap();

        let pinned = pin_workspace(
            &cfg,
            proj.to_str().unwrap(),
            Some("Alpha App"),
            Some("Safe Rust desktop companion"),
            &["rust".to_string(), "mcp".to_string()],
            true,
            true,
        )
        .expect("pin should succeed");

        assert_eq!(pinned.id, "alpha-app");
        assert_eq!(pinned.git_branch.as_deref(), Some("feat/anchor"));
        assert!(pinned.tech_stack.iter().any(|s| s == "Rust"));
        assert!(pinned.tech_stack.iter().any(|s| s == "Docs"));
        assert!(pinned.file_count >= 2);
        assert!(pinned.doc_count >= 1);

        let ctx = active_workspace_prompt_context(&cfg).expect("prompt context");
        assert!(ctx.contains("Alpha App"));
        assert!(ctx.contains("git:feat/anchor"));
        assert!(ctx.contains("Safe Rust desktop companion"));

        let updated = update_workspace_note(&cfg, None, "Focus on v0.1.37", true).unwrap();
        assert_eq!(updated.note, "Focus on v0.1.37");

        let snap = snapshot_workspaces(&cfg, &[pinned.path.clone()]);
        assert_eq!(snap.rag_linked_ids, vec!["alpha-app".to_string()]);
        let hub0 = build_workspace_hub_script_from_snapshot(&snap, 0, UiLang::Ko);
        assert!(!hub0.contains('\u{2715}'));
        assert!(!hub0.contains("]\\n\\q["));
        assert!(hub0.contains("RAG✓"));

        let md = export_workspace_markdown(&snap, UiLang::Ko);
        assert!(md.contains("Alpha App"));
        assert!(md.contains("feat/anchor"));

        assert!(unpin_workspace(&cfg, "alpha-app", true).unwrap());
        assert!(load_store(&cfg).anchors.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn blocks_sensitive_paths_and_secrets() {
        let root = temp_dir_case("sec");
        let cfg = root.join("cfg");
        let ssh_dir = root.join(".ssh");
        fs::create_dir_all(&ssh_dir).unwrap();
        assert!(pin_workspace(&cfg, ssh_dir.to_str().unwrap(), None, None, &[], true, true).is_err());

        let env_dir = root.join(".env");
        fs::create_dir_all(&env_dir).unwrap();
        assert!(pin_workspace(&cfg, env_dir.to_str().unwrap(), None, None, &[], true, true).is_err());

        let safe_dir = root.join("safe-proj");
        fs::create_dir_all(&safe_dir).unwrap();
        let fake_tok = ["ghp", "_1234567890abcdefghijklmnopqrstuvwx"].concat();
        assert!(pin_workspace(
            &cfg,
            safe_dir.to_str().unwrap(),
            Some("Safe"),
            Some(&fake_tok),
            &[],
            true,
            true
        )
        .is_err());
        let _ = fs::remove_dir_all(&root);
    }
}
