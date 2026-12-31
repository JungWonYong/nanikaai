use crate::agent_secretary::{self, StepPermission, StepStatus};
use crate::builtin_tools;
use crate::config_store;
use crate::i18n::UiLang;
use crate::morning_briefing;
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub const MAX_PLAN_FILES: usize = 200;
pub const MAX_UNDO_BATCHES: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrganizeMode {
    Category,
    DateMonth,
}

impl OrganizeMode {
    pub fn id(self) -> &'static str {
        match self {
            OrganizeMode::Category => "category",
            OrganizeMode::DateMonth => "date_month",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "category" | "cat" | "type" | "ext" | "분류" | "카테고리" | "カテゴリ" | "種別" => {
                Some(OrganizeMode::Category)
            }
            "date" | "date_month" | "month" | "ym" | "날짜" | "월별" | "日付" | "月別" => {
                Some(OrganizeMode::DateMonth)
            }
            _ => None,
        }
    }

    pub fn label(self, lang: UiLang) -> &'static str {
        match (self, lang) {
            (OrganizeMode::Category, UiLang::Ko) => "카테고리별",
            (OrganizeMode::Category, UiLang::Ja) => "カテゴリ別",
            (OrganizeMode::Category, UiLang::En) => "By Category",
            (OrganizeMode::DateMonth, UiLang::Ko) => "날짜(YYYY-MM)별",
            (OrganizeMode::DateMonth, UiLang::Ja) => "日付(YYYY-MM)別",
            (OrganizeMode::DateMonth, UiLang::En) => "By Month (YYYY-MM)",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlannedMove {
    pub file_name: String,
    pub from: String,
    pub to: String,
    pub bucket: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DryRunPlan {
    pub plan_id: String,
    pub created_at: String,
    pub root_dir: String,
    pub root_label: String,
    pub mode: OrganizeMode,
    pub moves: Vec<PlannedMove>,
    pub bucket_counts: BTreeMap<String, usize>,
    pub skipped_hidden_or_sensitive: usize,
    pub skipped_directories_or_links: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UndoMoveRecord {
    pub file_name: String,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UndoBatch {
    pub batch_id: String,
    pub timestamp: String,
    pub root_label: String,
    pub root_dir: String,
    pub mode: OrganizeMode,
    pub moves: Vec<UndoMoveRecord>,
    #[serde(default)]
    pub undone: bool,
    #[serde(default)]
    pub undone_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct UndoJournal {
    #[serde(default)]
    pub batches: Vec<UndoBatch>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ApplyResult {
    pub batch_id: String,
    pub root_label: String,
    pub moved_count: usize,
    pub skipped_count: usize,
    pub bucket_counts: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UndoResult {
    pub batch_id: String,
    pub root_label: String,
    pub restored_count: usize,
    pub skipped_count: usize,
    pub removed_empty_dirs: usize,
}

#[derive(Default)]
struct OrganizerRuntime {
    staged_plan: Option<DryRunPlan>,
    seq: u64,
}

fn global_organizer_slot() -> &'static Mutex<OrganizerRuntime> {
    static SLOT: OnceLock<Mutex<OrganizerRuntime>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(OrganizerRuntime::default()))
}

pub fn undo_journal_path(config_dir: &Path) -> PathBuf {
    config_dir.join("agent_undo.json")
}

/// Expand leading `~` or friendly shortcuts (`downloads`, `desktop`, `documents`) into a local path.
pub fn resolve_user_target_dir(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Target directory path is required.".to_string());
    }
    let home = config_store::user_home_dir();
    let lower = trimmed.to_ascii_lowercase();
    let candidate = match lower.as_str() {
        "downloads" | "download" | "다운로드" | "ダウンロード" => home.join("Downloads"),
        "desktop" | "바탕화면" | "デスクトップ" => home.join("Desktop"),
        "documents" | "docs" | "문서" | "書類" | "ドキュメント" => home.join("Documents"),
        _ if trimmed == "~" => home,
        _ if trimmed.starts_with("~/") || trimmed.starts_with("~\\") => {
            home.join(&trimmed[2..])
        }
        _ => PathBuf::from(trimmed),
    };
    validate_safe_organizer_dir(&candidate)
}

/// Strictly validates that `dir` is an existing non-system, non-sensitive local directory
/// (never filesystem root, bare home root, OS directory, `.ssh`/`.aws`/`.nanikaai`, or symlink root).
pub fn validate_safe_organizer_dir(dir: &Path) -> Result<PathBuf, String> {
    let raw_meta = fs::symlink_metadata(dir)
        .map_err(|_| "Target directory does not exist or cannot be accessed.".to_string())?;
    if raw_meta.file_type().is_symlink() {
        return Err("Symlink target directories are blocked for safety.".to_string());
    }
    if !raw_meta.is_dir() {
        return Err("Target path must be a directory.".to_string());
    }
    let canon = fs::canonicalize(dir)
        .map_err(|_| "Failed to canonicalize target directory.".to_string())?;
    if canon.parent().is_none() {
        return Err("Filesystem root directory cannot be organized.".to_string());
    }
    if let Ok(home_canon) = fs::canonicalize(config_store::user_home_dir()) {
        if canon == home_canon {
            return Err(
                "Bare home directory cannot be organized directly (choose a subfolder such as Downloads or Documents)."
                    .to_string(),
            );
        }
    }
    let norm = canon
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();

    const BLOCKED_EXACT: &[&str] = &[
        "/var",
        "/private/var",
        "/tmp",
        "/private/tmp",
        "/private",
    ];
    if BLOCKED_EXACT.contains(&norm.as_str()) {
        return Err("OS system directories are strictly blocked.".to_string());
    }

    const BLOCKED_PREFIXES: &[&str] = &[
        "/system",
        "/library",
        "/usr",
        "/etc",
        "/bin",
        "/sbin",
        "/proc",
        "/sys",
        "/dev",
        "/private/etc",
        "/var/db",
        "/var/root",
        "/var/log",
        "/var/run",
        "/private/var/db",
        "/private/var/root",
        "/private/var/log",
        "/private/var/run",
        "/applications",
        "c:/windows",
        "c:/program files",
        "c:/program files (x86)",
        "c:/programdata",
    ];
    for pfx in BLOCKED_PREFIXES {
        if norm == *pfx || norm.starts_with(&format!("{pfx}/")) {
            return Err("OS system directories are strictly blocked.".to_string());
        }
    }

    const BLOCKED_SEGMENTS: &[&str] = &[
        ".ssh",
        ".aws",
        ".gnupg",
        ".kube",
        ".nanikaai",
        ".git",
        ".config",
        "keychains",
    ];
    for comp in canon.components() {
        let seg = comp.as_os_str().to_string_lossy().to_ascii_lowercase();
        if BLOCKED_SEGMENTS.contains(&seg.as_str()) {
            return Err(format!("Sensitive directory '{seg}' is strictly blocked."));
        }
    }

    if builtin_tools::is_sensitive_path(&canon) {
        return Err("Sensitive path is strictly blocked.".to_string());
    }
    Ok(canon)
}

/// Deterministic zero-LLM category classifier for common desktop/download extensions.
pub fn classify_extension_bucket(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "markdown"
        | "rtf" | "csv" | "tsv" | "hwp" | "hwpx" | "pages" | "numbers" | "key" | "epub" | "odt"
        | "ods" | "odp" => "Documents",
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "heic" | "bmp" | "tif" | "tiff"
        | "ico" | "psd" | "ai" => "Images",
        "mp4" | "mov" | "mkv" | "avi" | "webm" | "m4v" | "wmv" => "Videos",
        "mp3" | "wav" | "m4a" | "flac" | "ogg" | "aac" | "opus" => "Audio",
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "7z" | "rar" | "dmg" | "pkg" | "iso"
        | "nar" => "Archives",
        "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "json" | "yaml" | "yml" | "toml" | "html"
        | "htm" | "css" | "scss" | "sh" | "zsh" | "bash" | "sql" | "go" | "java" | "kt" | "c"
        | "cc" | "cpp" | "h" | "hpp" | "swift" | "rb" | "php" | "xml" => "Code",
        _ => "Other",
    }
}

fn classify_date_bucket(meta: &fs::Metadata) -> String {
    if let Ok(mtime) = meta.modified() {
        let dt: DateTime<Local> = mtime.into();
        return dt.format("%Y-%m").to_string();
    }
    "Undated".to_string()
}

fn is_hidden_or_sensitive_file(path: &Path, name: &str) -> bool {
    if name.starts_with('.') {
        return true;
    }
    let low = name.to_ascii_lowercase();
    if low.ends_with(".pem")
        || low.ends_with(".key")
        || low.ends_with(".p12")
        || low.ends_with(".pfx")
        || low.ends_with(".kdbx")
        || low.contains("id_rsa")
        || low.contains("id_ed25519")
        || low.starts_with("credentials")
        || low.ends_with(".env")
        || low.contains(".env.")
    {
        return true;
    }
    builtin_tools::is_sensitive_path(path)
}

fn choose_non_colliding_dst(
    bucket_dir: &Path,
    file_name: &str,
    reserved: &mut BTreeSet<PathBuf>,
) -> PathBuf {
    let initial = bucket_dir.join(file_name);
    if !initial.exists() && !reserved.contains(&initial) {
        reserved.insert(initial.clone());
        return initial;
    }
    let p = Path::new(file_name);
    let stem = p
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(file_name);
    let ext = p.extension().and_then(|e| e.to_str());
    for n in 1..=999u32 {
        let candidate_name = match ext {
            Some(e) if !e.is_empty() => format!("{stem} ({n}).{e}"),
            _ => format!("{stem} ({n})"),
        };
        let cand = bucket_dir.join(candidate_name);
        if !cand.exists() && !reserved.contains(&cand) {
            reserved.insert(cand.clone());
            return cand;
        }
    }
    reserved.insert(initial.clone());
    initial
}

/// Read-only dry-run planner: scans top-level regular files in `target_dir` without modifying disk.
pub fn build_dry_run_plan(target_dir: &Path, mode: OrganizeMode) -> Result<DryRunPlan, String> {
    let canon_root = validate_safe_organizer_dir(target_dir)?;
    let root_label = canon_root
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("folder")
        .to_string();

    let entries = fs::read_dir(&canon_root)
        .map_err(|e| format!("Failed to read directory: {e}"))?;
    let mut regular_files: Vec<(String, PathBuf, fs::Metadata)> = Vec::new();
    let mut skipped_hidden_or_sensitive = 0usize;
    let mut skipped_directories_or_links = 0usize;

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || meta.is_dir() {
            skipped_directories_or_links += 1;
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if is_hidden_or_sensitive_file(&path, &name) {
            skipped_hidden_or_sensitive += 1;
            continue;
        }
        regular_files.push((name, path, meta));
    }

    regular_files.sort_by(|a, b| a.0.cmp(&b.0));
    regular_files.truncate(MAX_PLAN_FILES);

    let mut moves = Vec::with_capacity(regular_files.len());
    let mut bucket_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut reserved: BTreeSet<PathBuf> = BTreeSet::new();

    for (name, src_path, meta) in regular_files {
        let bucket = match mode {
            OrganizeMode::Category => classify_extension_bucket(&src_path).to_string(),
            OrganizeMode::DateMonth => classify_date_bucket(&meta),
        };
        let dst_dir = canon_root.join(&bucket);
        let dst_path = choose_non_colliding_dst(&dst_dir, &name, &mut reserved);
        *bucket_counts.entry(bucket.clone()).or_insert(0) += 1;
        moves.push(PlannedMove {
            file_name: name,
            from: src_path.to_string_lossy().to_string(),
            to: dst_path.to_string_lossy().to_string(),
            bucket,
        });
    }

    let plan_id = {
        let mut g = global_organizer_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.seq += 1;
        format!("plan-{}-{}", Local::now().format("%Y%m%d%H%M%S"), g.seq)
    };

    Ok(DryRunPlan {
        plan_id,
        created_at: Local::now().format("%Y-%m-%d %H:%M").to_string(),
        root_dir: canon_root.to_string_lossy().to_string(),
        root_label,
        mode,
        moves,
        bucket_counts,
        skipped_hidden_or_sensitive,
        skipped_directories_or_links,
    })
}

pub fn load_undo_journal(config_dir: &Path) -> UndoJournal {
    let path = undo_journal_path(config_dir);
    let Ok(raw) = fs::read_to_string(path) else {
        return UndoJournal::default();
    };
    let mut j: UndoJournal = serde_json::from_str(&raw).unwrap_or_default();
    j.batches.truncate(MAX_UNDO_BATCHES);
    j
}

pub fn save_undo_journal(config_dir: &Path, journal: &UndoJournal) -> Result<bool, String> {
    fs::create_dir_all(config_dir).map_err(|e| format!("create undo dir failed: {e}"))?;
    let mut clean = journal.clone();
    clean.batches.truncate(MAX_UNDO_BATCHES);
    let payload = serde_json::to_string_pretty(&clean)
        .map_err(|e| format!("serialize undo journal failed: {e}"))?;
    let dst = undo_journal_path(config_dir);
    if fs::read(&dst).ok().as_deref() == Some(payload.as_bytes()) {
        return Ok(false);
    }
    let tmp = config_dir.join("agent_undo.json.tmp");
    fs::write(&tmp, payload.as_bytes()).map_err(|e| format!("write undo tmp failed: {e}"))?;
    if fs::rename(&tmp, &dst).is_err() {
        let _ = fs::remove_file(&dst);
        fs::rename(&tmp, &dst).map_err(|e| format!("commit undo journal failed: {e}"))?;
    }
    Ok(true)
}

/// Stage a dry-run plan in memory and display its preview & approval step on the Chalkboard.
pub fn stage_dry_run_on_chalkboard(
    target_dir: &Path,
    mode: OrganizeMode,
    lang: UiLang,
) -> Result<(DryRunPlan, String), String> {
    let plan = build_dry_run_plan(target_dir, mode)?;
    let move_n = plan.moves.len();
    let bucket_summary = format_bucket_summary(&plan.bucket_counts);

    {
        let mut g = global_organizer_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.staged_plan = if move_n > 0 { Some(plan.clone()) } else { None };
    }

    let mission_title = match lang {
        UiLang::Ko => format!("폴더 정리 드라이런 · {} ({})", plan.root_label, mode.label(lang)),
        UiLang::Ja => format!("フォルダ整理ドライラン · {} ({})", plan.root_label, mode.label(lang)),
        UiLang::En => format!("Folder Organize Dry-Run · {} ({})", plan.root_label, mode.label(lang)),
    };
    let steps = match lang {
        UiLang::Ko => vec![
            "대상 폴더 보안 경계·민감 파일 제외 점검".to_string(),
            format!("드라이런 분류 계획 수립 ({move_n}건)"),
            "1클릭 승인 후 안전 이동 & Undo 저널 기록".to_string(),
        ],
        UiLang::Ja => vec![
            "対象フォルダの安全境界・機密除外を確認".to_string(),
            format!("ドライラン分類計画を作成（{move_n}件）"),
            "1クリック承認後に安全移動＆Undo履歴記録".to_string(),
        ],
        UiLang::En => vec![
            "Verify folder safety boundary & exclude secrets".to_string(),
            format!("Build dry-run classification plan ({move_n} files)"),
            "Move safely after 1-click approval & save Undo log".to_string(),
        ],
    };
    let _ = agent_secretary::start_custom_mission(
        &mission_title,
        &steps,
        StepPermission::WriteLocal,
        Some("folder_organize"),
        lang,
    );
    let _ = agent_secretary::update_mission_step(
        1,
        StepStatus::Done,
        Some(&format!("OK (skipped {} sensitive)", plan.skipped_hidden_or_sensitive)),
    );
    let _ = agent_secretary::update_mission_step(
        2,
        StepStatus::Done,
        Some(if bucket_summary.is_empty() {
            "0 files to move"
        } else {
            &bucket_summary
        }),
    );

    if move_n == 0 {
        let _ = agent_secretary::update_mission_step(
            3,
            StepStatus::Skipped,
            Some("No movable files"),
        );
    } else {
        let approve_sum = match lang {
            UiLang::Ko => format!(
                "'{}' 폴더의 {}개 파일을 분류 이동할까요? (언제든 1클릭 Undo 가능)",
                plan.root_label, move_n
            ),
            UiLang::Ja => format!(
                "「{}」内の{}件を分類移動しますか？（いつでも1クリックUndo可能）",
                plan.root_label, move_n
            ),
            UiLang::En => format!(
                "Move {} files inside '{}' into folders? (1-click Undo saved)",
                move_n, plan.root_label
            ),
        };
        let mut diff_lines: Vec<agent_secretary::ApprovalDiffLine> = plan
            .moves
            .iter()
            .take(4)
            .map(|mv| {
                agent_secretary::ApprovalDiffLine::new(
                    agent_secretary::ApprovalDiffKind::Modify,
                    &format!("{} -> {}/{}", mv.file_name, mv.bucket, mv.file_name),
                )
            })
            .collect();
        if move_n > 4 {
            diff_lines.push(agent_secretary::ApprovalDiffLine::new(
                agent_secretary::ApprovalDiffKind::Context,
                &format!("... +{} more files · 1-click Undo saved", move_n - 4),
            ));
        }
        let _ = agent_secretary::request_step_approval_with_preview(
            3,
            "folder_organize",
            &approve_sum,
            StepPermission::WriteLocal,
            Some(&bucket_summary),
            diff_lines,
            true,
            Some("local_folder"),
        );
    }

    let script = build_dry_run_balloon_script(&plan, lang);
    Ok((plan, script))
}

pub fn current_staged_plan() -> Option<DryRunPlan> {
    global_organizer_slot()
        .lock()
        .ok()
        .and_then(|g| g.staged_plan.clone())
}

pub fn clear_staged_plan() {
    if let Ok(mut g) = global_organizer_slot().lock() {
        g.staged_plan = None;
    }
}

/// Apply the currently staged (or explicit) dry-run plan with collision avoidance and transactional Undo logging.
pub fn apply_staged_plan(
    config_dir: &Path,
    expected_plan_id: Option<&str>,
    lang: UiLang,
) -> Result<(ApplyResult, String), String> {
    let plan = {
        let mut g = global_organizer_slot().lock().unwrap_or_else(|e| e.into_inner());
        let Some(p) = g.staged_plan.clone() else {
            return Err("No staged dry-run organize plan waiting for approval.".to_string());
        };
        if let Some(req_id) = expected_plan_id.map(str::trim).filter(|s| !s.is_empty()) {
            if p.plan_id != req_id {
                return Err(format!(
                    "Plan ID mismatch: expected '{}', staged '{}'.",
                    req_id, p.plan_id
                ));
            }
        }
        g.staged_plan = None;
        p
    };

    let res = execute_plan_moves(config_dir, &plan)?;
    let _ = agent_secretary::update_mission_step(
        3,
        StepStatus::Done,
        Some(&format!("Moved {} files (Undo: {})", res.moved_count, res.batch_id)),
    );
    let script = build_apply_done_balloon_script(&res, lang);
    Ok((res, script))
}

/// Execute a validated `DryRunPlan` cleanly without overwriting any existing file, writing `agent_undo.json`.
pub fn execute_plan_moves(config_dir: &Path, plan: &DryRunPlan) -> Result<ApplyResult, String> {
    let canon_root = validate_safe_organizer_dir(Path::new(&plan.root_dir))?;
    let mut executed_moves = Vec::with_capacity(plan.moves.len());
    let mut skipped_count = 0usize;
    let mut bucket_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut reserved: BTreeSet<PathBuf> = BTreeSet::new();

    for mv in &plan.moves {
        let src = PathBuf::from(&mv.from);
        let Ok(src_meta) = fs::symlink_metadata(&src) else {
            skipped_count += 1;
            continue;
        };
        if src_meta.file_type().is_symlink()
            || !src_meta.is_file()
            || is_hidden_or_sensitive_file(&src, &mv.file_name)
        {
            skipped_count += 1;
            continue;
        }
        let Ok(src_canon) = fs::canonicalize(&src) else {
            skipped_count += 1;
            continue;
        };
        if !src_canon.starts_with(&canon_root) {
            skipped_count += 1;
            continue;
        }
        let bucket_dir = canon_root.join(&mv.bucket);
        if fs::create_dir_all(&bucket_dir).is_err() {
            skipped_count += 1;
            continue;
        }
        let dst = choose_non_colliding_dst(&bucket_dir, &mv.file_name, &mut reserved);
        if !dst.starts_with(&canon_root) || dst.exists() {
            skipped_count += 1;
            continue;
        }
        if fs::rename(&src, &dst).is_ok() {
            *bucket_counts.entry(mv.bucket.clone()).or_insert(0) += 1;
            executed_moves.push(UndoMoveRecord {
                file_name: mv.file_name.clone(),
                from: src.to_string_lossy().to_string(),
                to: dst.to_string_lossy().to_string(),
            });
        } else {
            skipped_count += 1;
        }
    }

    let batch_id = format!(
        "undo-{}-{}",
        Local::now().format("%Y%m%d%H%M%S"),
        executed_moves.len()
    );
    let moved_count = executed_moves.len();
    if moved_count > 0 {
        let mut journal = load_undo_journal(config_dir);
        journal.batches.insert(
            0,
            UndoBatch {
                batch_id: batch_id.clone(),
                timestamp: Local::now().format("%Y-%m-%d %H:%M").to_string(),
                root_label: plan.root_label.clone(),
                root_dir: plan.root_dir.clone(),
                mode: plan.mode,
                moves: executed_moves,
                undone: false,
                undone_at: None,
            },
        );
        journal.batches.truncate(MAX_UNDO_BATCHES);
        save_undo_journal(config_dir, &journal)?;
        let _ = crate::agent_inbox::push_global_inbox_item(
            crate::agent_inbox::InboxSource::Organizer,
            crate::agent_inbox::InboxSeverity::Completed,
            &format!("{} ({moved_count} files)", plan.root_label),
            &format!("Batch {batch_id} moved {moved_count} files (Undo supported)"),
            "/organize undo",
        );
    }

    Ok(ApplyResult {
        batch_id,
        root_label: plan.root_label.clone(),
        moved_count,
        skipped_count,
        bucket_counts,
    })
}

/// Safely roll back the most recent (or specified) undo batch without ever deleting user files.
pub fn undo_batch(
    config_dir: &Path,
    batch_id: Option<&str>,
    lang: UiLang,
) -> Result<(UndoResult, String), String> {
    let mut journal = load_undo_journal(config_dir);
    let idx = if let Some(target_id) = batch_id.map(str::trim).filter(|s| !s.is_empty()) {
        journal
            .batches
            .iter()
            .position(|b| b.batch_id == target_id && !b.undone)
            .ok_or_else(|| format!("Undo batch '{target_id}' not found or already undone."))?
    } else {
        journal
            .batches
            .iter()
            .position(|b| !b.undone)
            .ok_or_else(|| "No active organize batch available to undo.".to_string())?
    };

    let batch = journal.batches[idx].clone();
    let canon_root = validate_safe_organizer_dir(Path::new(&batch.root_dir))?;
    let mut restored_count = 0usize;
    let mut skipped_count = 0usize;
    let mut touched_dirs: BTreeSet<PathBuf> = BTreeSet::new();

    for mv in batch.moves.iter().rev() {
        let cur = PathBuf::from(&mv.to);
        let orig = PathBuf::from(&mv.from);
        if !cur.exists() || orig.exists() {
            skipped_count += 1;
            continue;
        }
        let Ok(cur_canon) = fs::canonicalize(&cur) else {
            skipped_count += 1;
            continue;
        };
        if !cur_canon.starts_with(&canon_root) || !orig.starts_with(&canon_root) {
            skipped_count += 1;
            continue;
        }
        if let Some(parent) = cur.parent() {
            if parent != canon_root && parent.starts_with(&canon_root) {
                touched_dirs.insert(parent.to_path_buf());
            }
        }
        if fs::rename(&cur, &orig).is_ok() {
            restored_count += 1;
        } else {
            skipped_count += 1;
        }
    }

    // Remove only empty category folders we created (never remove_dir_all!)
    let mut removed_empty_dirs = 0usize;
    for d in touched_dirs {
        if fs::remove_dir(&d).is_ok() {
            removed_empty_dirs += 1;
        }
    }

    if let Some(slot) = journal.batches.get_mut(idx) {
        slot.undone = true;
        slot.undone_at = Some(Local::now().format("%Y-%m-%d %H:%M").to_string());
    }
    save_undo_journal(config_dir, &journal)?;

    let res = UndoResult {
        batch_id: batch.batch_id,
        root_label: batch.root_label,
        restored_count,
        skipped_count,
        removed_empty_dirs,
    };
    let script = build_undo_done_balloon_script(&res, lang);
    Ok((res, script))
}

fn format_bucket_summary(counts: &BTreeMap<String, usize>) -> String {
    counts
        .iter()
        .map(|(k, v)| format!("{k}:{v}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Interactive Engineer Mode balloon hub for 1-click dry-run & safe Undo.
pub fn build_organizer_hub_script(config_dir: &Path, lang: UiLang) -> String {
    let journal = load_undo_journal(config_dir);
    let undo_avail = journal.batches.iter().filter(|b| !b.undone).count();
    let staged = current_staged_plan();
    let esc = morning_briefing::escape_sakura_plain;

    let mut out = match lang {
        UiLang::Ko => format!(
            "\\_q\\0\\s[20]🗂 로컬 폴더 정리 비서 (드라이런·승인·Undo)\\n복구 이력: {}건 · 민감 경로(.ssh/.env/키) 보호",
            undo_avail
        ),
        UiLang::Ja => format!(
            "\\_q\\0\\s[20]🗂 ローカルフォルダ整理秘書（ドライラン・承認・Undo）\\n復元履歴: {}件 · 機密経路(.ssh/.env/鍵)を保護",
            undo_avail
        ),
        UiLang::En => format!(
            "\\_q\\0\\s[20]🗂 Folder Organizer (Dry-Run · Approve · Undo)\\nUndo batches: {} · Sensitive paths blocked",
            undo_avail
        ),
    };

    if let Some(ref p) = staged {
        let lbl = esc(&p.root_label);
        match lang {
            UiLang::Ko => out.push_str(&format!(
                "\\q[✓ 대기 중 계획 실행 ({} · {}건),__org_apply__]",
                lbl,
                p.moves.len()
            )),
            UiLang::Ja => out.push_str(&format!(
                "\\q[✓ 承認待ち計画を実行（{}・{}件）,__org_apply__]",
                lbl,
                p.moves.len()
            )),
            UiLang::En => out.push_str(&format!(
                "\\q[✓ Apply Staged Plan ({} · {} files),__org_apply__]",
                lbl,
                p.moves.len()
            )),
        }
    }

    match lang {
        UiLang::Ko => {
            out.push_str("\\q[📥 Downloads 카테고리 드라이런,__org_dry_downloads_category__]");
            out.push_str("\\q[📅 Downloads 날짜(YYYY-MM) 드라이런,__org_dry_downloads_date__]");
            out.push_str("\\q[🖥 Desktop 카테고리 드라이런,__org_dry_desktop_category__]");
            if undo_avail > 0 {
                out.push_str("\\q[↩ 직전 정리 원복(Undo),__org_undo_latest__]");
            }
            out.push_str("\\q[🖍 칠판 열기,__agent_open_board__]\\_q\\1\\s[14]먼저 드라이런으로 보여드리고, 승인하실 때만 안전하게 옮길게요!\\e");
        }
        UiLang::Ja => {
            out.push_str("\\q[📥 Downloads カテゴリ別ドライラン,__org_dry_downloads_category__]");
            out.push_str("\\q[📅 Downloads 月別(YYYY-MM)ドライラン,__org_dry_downloads_date__]");
            out.push_str("\\q[🖥 Desktop カテゴリ別ドライラン,__org_dry_desktop_category__]");
            if undo_avail > 0 {
                out.push_str("\\q[↩ 直前の整理を元に戻す(Undo),__org_undo_latest__]");
            }
            out.push_str("\\q[🖍 黒板を開く,__agent_open_board__]\\_q\\1\\s[14]まずドライランで確認してから、承認後に安全に移動するよ！\\e");
        }
        UiLang::En => {
            out.push_str("\\q[📥 Downloads Dry-Run (Category),__org_dry_downloads_category__]");
            out.push_str("\\q[📅 Downloads Dry-Run (YYYY-MM),__org_dry_downloads_date__]");
            out.push_str("\\q[🖥 Desktop Dry-Run (Category),__org_dry_desktop_category__]");
            if undo_avail > 0 {
                out.push_str("\\q[↩ Undo Last Batch,__org_undo_latest__]");
            }
            out.push_str("\\q[🖍 Open Chalkboard,__agent_open_board__]\\_q\\1\\s[14]Dry-run preview first, move only after your 1-click approval!\\e");
        }
    }
    out
}

pub fn build_dry_run_balloon_script(plan: &DryRunPlan, lang: UiLang) -> String {
    let esc = morning_briefing::escape_sakura_plain;
    let lbl = esc(&plan.root_label);
    let summary = esc(&format_bucket_summary(&plan.bucket_counts));
    if plan.moves.is_empty() {
        return match lang {
            UiLang::Ko => format!(
                "\\0\\s[20]🗂 「{}」 폴더 점검 완료! 정리할 최상위 일반 파일이 없어요 (이미 깔끔합니다).\\1\\s[14]완벽하게 정돈되어 있어요!\\e",
                lbl
            ),
            UiLang::Ja => format!(
                "\\0\\s[20]🗂 「{}」を点検しました！整理対象の通常ファイルはありません（すでに綺麗です）。\\1\\s[14]もう片付いてるね！\\e",
                lbl
            ),
            UiLang::En => format!(
                "\\0\\s[20]🗂 Checked '{}' — no movable top-level files found (already tidy!).\\1\\s[14]Super clean already!\\e",
                lbl
            ),
        };
    }
    match lang {
        UiLang::Ko => format!(
            "\\_q\\0\\s[20]🗂 드라이런 미리보기 · 「{}」 ({}건)\\n분류 예정: {}\\n\\q[✓ 승인 후 안전 이동,__org_apply__]\\n\\q[× 취소,__org_cancel__]  \\q[🖍 칠판 보기,__agent_open_board__]\\_q\\1\\s[14]덮어쓰기 없이 옮기고 Undo 기록도 남길게요!\\e",
            lbl,
            plan.moves.len(),
            summary
        ),
        UiLang::Ja => format!(
            "\\_q\\0\\s[20]🗂 ドライラン確認 · 「{}」（{}件）\\n分類予定: {}\\n\\q[✓ 承認して安全移動,__org_apply__]\\n\\q[× キャンセル,__org_cancel__]  \\q[🖍 黒板を見る,__agent_open_board__]\\_q\\1\\s[14]上書きなしで移動してUndo履歴も保存するよ！\\e",
            lbl,
            plan.moves.len(),
            summary
        ),
        UiLang::En => format!(
            "\\_q\\0\\s[20]🗂 Dry-Run Preview · '{}' ({} files)\\nBuckets: {}\\n\\q[✓ Approve & Move Safely,__org_apply__]\\n\\q[× Cancel,__org_cancel__]  \\q[🖍 Chalkboard,__agent_open_board__]\\_q\\1\\s[14]No overwrites and full 1-click Undo saved!\\e",
            lbl,
            plan.moves.len(),
            summary
        ),
    }
}

pub fn build_apply_done_balloon_script(res: &ApplyResult, lang: UiLang) -> String {
    let esc = morning_briefing::escape_sakura_plain;
    let lbl = esc(&res.root_label);
    match lang {
        UiLang::Ko => format!(
            "\\_q\\0\\s[20]✅ 「{}」 폴더 정리 완료! ({}개 안전 이동 · Undo 저널 저장됨)\\n\\q[↩ 바로 원복(Undo),__org_undo_latest__]  \\q[🖍 칠판 보기,__agent_open_board__]\\_q\\1\\s[14]마음에 안 들면 언제든 1클릭으로 되돌릴 수 있어요!\\e",
            lbl, res.moved_count
        ),
        UiLang::Ja => format!(
            "\\_q\\0\\s[20]✅ 「{}」の整理完了！（{}件を安全移動・Undo記録済み）\\n\\q[↩ すぐ元に戻す(Undo),__org_undo_latest__]  \\q[🖍 黒板を見る,__agent_open_board__]\\_q\\1\\s[14]いつでも1クリックで元に戻せるよ！\\e",
            lbl, res.moved_count
        ),
        UiLang::En => format!(
            "\\_q\\0\\s[20]✅ Organized '{}' ({} files moved safely · Undo journal saved)\\n\\q[↩ Undo Now,__org_undo_latest__]  \\q[🖍 Chalkboard,__agent_open_board__]\\_q\\1\\s[14]You can revert in 1 click anytime!\\e",
            lbl, res.moved_count
        ),
    }
}

pub fn build_undo_done_balloon_script(res: &UndoResult, lang: UiLang) -> String {
    let esc = morning_briefing::escape_sakura_plain;
    let lbl = esc(&res.root_label);
    match lang {
        UiLang::Ko => format!(
            "\\0\\s[20]↩ 「{}」 정리 원복 완료! ({}개 파일 복원 · 빈 폴더 {}개 정리)\\1\\s[14]원래 자리로 깔끔하게 돌려놓았어요!\\e",
            lbl, res.restored_count, res.removed_empty_dirs
        ),
        UiLang::Ja => format!(
            "\\0\\s[20]↩ 「{}」の整理を元に戻しました！（{}件復元・空フォルダ{}件整理）\\1\\s[14]元の場所へきれいに戻したよ！\\e",
            lbl, res.restored_count, res.removed_empty_dirs
        ),
        UiLang::En => format!(
            "\\0\\s[20]↩ Undid '{}' organization ({} files restored, {} empty folders cleaned)!\\1\\s[14]Everything is right back where it was!\\e",
            lbl, res.restored_count, res.removed_empty_dirs
        ),
    }
}

/// Privacy-safe JSON summary for HTTP `/api/organize` and MCP `nanikaai://organizer/history`
/// (exposes folder basenames & counts without leaking raw OS user home paths).
pub fn organizer_status_json(config_dir: &Path) -> Value {
    let journal = load_undo_journal(config_dir);
    let staged = current_staged_plan();
    let undo_available = journal.batches.iter().filter(|b| !b.undone).count();
    json!({
        "staged_plan": staged.map(|p| json!({
            "plan_id": p.plan_id,
            "created_at": p.created_at,
            "root_label": p.root_label,
            "mode": p.mode.id(),
            "move_count": p.moves.len(),
            "bucket_counts": p.bucket_counts,
            "skipped_hidden_or_sensitive": p.skipped_hidden_or_sensitive,
            "skipped_directories_or_links": p.skipped_directories_or_links,
            "preview_moves": p.moves.iter().take(12).map(|m| json!({
                "file_name": m.file_name,
                "bucket": m.bucket,
            })).collect::<Vec<_>>(),
        })),
        "undo_available_count": undo_available,
        "history_count": journal.batches.len(),
        "history": journal.batches.iter().map(|b| json!({
            "batch_id": b.batch_id,
            "timestamp": b.timestamp,
            "root_label": b.root_label,
            "mode": b.mode.id(),
            "moved_count": b.moves.len(),
            "undone": b.undone,
            "undone_at": b.undone_at,
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn fresh_dir(tag: &str) -> PathBuf {
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "nanikaai_organizer_{tag}_{}_{}",
            std::process::id(),
            ns
        ));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn blocks_sensitive_and_system_directories() {
        assert!(validate_safe_organizer_dir(Path::new("/")).is_err());
        assert!(validate_safe_organizer_dir(Path::new("/etc")).is_err());
        let home = config_store::user_home_dir();
        if home.exists() {
            assert!(validate_safe_organizer_dir(&home).is_err());
        }
        let tmp = fresh_dir("sens");
        let ssh_dir = tmp.join(".ssh");
        fs::create_dir_all(&ssh_dir).unwrap();
        assert!(validate_safe_organizer_dir(&ssh_dir).is_err());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn dry_run_apply_collision_avoidance_and_undo_roundtrip() {
        let _guard = agent_secretary::acquire_test_lock();
        let cfg = fresh_dir("cfg");
        let target = fresh_dir("inbox");
        agent_secretary::set_agent_storage_dir(cfg.clone());

        fs::write(target.join("report.pdf"), b"pdf-a").unwrap();
        fs::write(target.join("photo.png"), b"img-a").unwrap();
        fs::write(target.join("script.rs"), b"fn main(){}").unwrap();
        // Hidden & sensitive files MUST be skipped
        fs::write(target.join(".env"), b"SECRET=1").unwrap();
        fs::write(target.join("id_rsa"), b"key").unwrap();
        // Pre-existing collision in Documents/report.pdf MUST NOT be overwritten
        fs::create_dir_all(target.join("Documents")).unwrap();
        fs::write(target.join("Documents/report.pdf"), b"original-keep").unwrap();

        let (plan, script) =
            stage_dry_run_on_chalkboard(&target, OrganizeMode::Category, UiLang::Ko).unwrap();
        assert_eq!(plan.moves.len(), 3);
        assert_eq!(plan.skipped_hidden_or_sensitive, 2);
        assert!(script.contains("__org_apply__"));
        assert!(target.join("report.pdf").exists(), "dry-run must never move files");

        let (applied, apply_script) = apply_staged_plan(&cfg, Some(&plan.plan_id), UiLang::Ko).unwrap();
        assert_eq!(applied.moved_count, 3);
        assert!(apply_script.contains("__org_undo_latest__"));
        // Original file preserved untouched, moved file got (1) suffix!
        assert_eq!(
            fs::read(target.join("Documents/report.pdf")).unwrap(),
            b"original-keep"
        );
        assert_eq!(
            fs::read(target.join("Documents/report (1).pdf")).unwrap(),
            b"pdf-a"
        );
        assert!(target.join("Images/photo.png").exists());
        assert!(target.join("Code/script.rs").exists());
        // Sensitive files never touched
        assert!(target.join(".env").exists());
        assert!(target.join("id_rsa").exists());

        // Atomic dirty-checked journal saved
        let j = load_undo_journal(&cfg);
        assert_eq!(j.batches.len(), 1);
        assert!(!save_undo_journal(&cfg, &j).unwrap());

        // 1-click Undo restores all 3 files and removes empty Images/Code folders while keeping Documents/report.pdf!
        let (undone, undo_script) = undo_batch(&cfg, Some(&applied.batch_id), UiLang::Ko).unwrap();
        assert_eq!(undone.restored_count, 3);
        assert_eq!(undone.removed_empty_dirs, 2);
        assert!(undo_script.contains("원복 완료"));
        assert_eq!(fs::read(target.join("report.pdf")).unwrap(), b"pdf-a");
        assert_eq!(
            fs::read(target.join("Documents/report.pdf")).unwrap(),
            b"original-keep"
        );
        assert!(target.join("photo.png").exists());
        assert!(target.join("script.rs").exists());
        assert!(!target.join("Images").exists());
        assert!(!target.join("Code").exists());

        let _ = fs::remove_dir_all(&cfg);
        let _ = fs::remove_dir_all(&target);
    }
}
