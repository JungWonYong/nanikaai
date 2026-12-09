use crate::accessory_utils::{sanitize_clipboard_for_ai, MemoStore};
use crate::i18n::UiLang;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::Path;

/// Maximum input payload size (32 KiB) accepted by Quick Capture.
pub const MAX_CAPTURE_BYTES: usize = 32 * 1024;
/// Maximum number of action items scheduled into the Open-Book Task Diary in one capture.
pub const MAX_CAPTURE_DIARY_TASKS: usize = 12;
/// Maximum number of notes/ideas saved into Quick Sticky Memos in one capture.
pub const MAX_CAPTURE_MEMOS: usize = 15;
/// Maximum display length per captured item.
pub const MAX_CAPTURE_ITEM_CHARS: usize = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureTarget {
    Auto,
    Diary,
    Memos,
}

impl CaptureTarget {
    pub fn parse(raw: Option<&str>) -> Result<Self, String> {
        let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(Self::Auto);
        };
        match s.to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "diary" | "tasks" | "task" => Ok(Self::Diary),
            "memos" | "memo" | "notes" | "note" => Ok(Self::Memos),
            other => Err(format!(
                "Invalid capture target '{other}': expected auto, diary, or memos."
            )),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Diary => "diary",
            Self::Memos => "memos",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapturePlan {
    pub target: CaptureTarget,
    pub title: String,
    pub diary_tasks: Vec<String>,
    pub memo_items: Vec<String>,
    pub redacted_secret_lines: usize,
    pub skipped_completed_lines: usize,
    pub skipped_duplicates: usize,
    pub total_input_lines: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureResult {
    pub dry_run: bool,
    pub target: CaptureTarget,
    pub title: String,
    pub diary_planned_count: usize,
    pub memos_added_count: usize,
    pub diary_tasks: Vec<String>,
    pub memo_items: Vec<String>,
    pub redacted_secret_lines: usize,
    pub skipped_completed_lines: usize,
    pub skipped_duplicates: usize,
    pub diary_opened: bool,
}

fn is_separator_line(trimmed: &str) -> bool {
    trimmed.len() >= 3
        && trimmed
            .chars()
            .all(|c| matches!(c, '-' | '=' | '*' | '_' | '─' | '━' | '―' | ' '))
}

fn is_completed_checkbox(trimmed: &str) -> bool {
    let low = trimmed.to_ascii_lowercase();
    low.starts_with("- [x]")
        || low.starts_with("* [x]")
        || low.starts_with("[x]")
        || trimmed.starts_with("☑")
        || trimmed.starts_with("✅")
        || trimmed.starts_with("- [✓]")
        || trimmed.starts_with("[✓]")
}

fn strip_numbered_prefix(s: &str) -> Option<&str> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == 0 || i > 3 || i >= bytes.len() {
        return None;
    }
    let rest = &s[i..];
    if let Some(after) = rest
        .strip_prefix(". ")
        .or_else(|| rest.strip_prefix(") "))
        .or_else(|| rest.strip_prefix("、"))
        .or_else(|| rest.strip_prefix("．"))
    {
        return Some(after.trim());
    }
    None
}

fn strip_open_checkbox_or_bullet(trimmed: &str) -> (&str, bool) {
    // Returns (cleaned_body, explicit_task_marker)
    for pfx in ["- [ ] ", "* [ ] ", "[ ] ", "- [] ", "[] ", "☐ ", "□ "] {
        if let Some(rest) = trimmed.strip_prefix(pfx) {
            return (rest.trim(), true);
        }
    }
    if let Some(rest) = strip_numbered_prefix(trimmed) {
        return (rest, true);
    }
    for pfx in ["- ", "* ", "• ", "・", "‣ ", "▪ ", "– ", "— "] {
        if let Some(rest) = trimmed.strip_prefix(pfx) {
            return (rest.trim(), false);
        }
    }
    (trimmed, false)
}

fn strip_prefix_ci<'a>(s: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    let low = s.to_ascii_lowercase();
    for pfx in prefixes {
        if low.starts_with(pfx) {
            return Some(s[pfx.len()..].trim());
        }
    }
    None
}

fn classify_and_strip_body(raw_body: &str, explicit_task_marker: bool) -> (String, bool) {
    // Explicit memo/note markers always route to Sticky Memos
    let memo_ascii_prefixes = ["memo:", "note:", "idea:", "ref:", "link:", "fyi:"];
    if let Some(rest) = strip_prefix_ci(raw_body, &memo_ascii_prefixes) {
        return (rest.to_string(), false);
    }
    for jp_memo in [
        "メモ:", "メモ：", "アイデア:", "アイデア：", "備忘:", "備忘：", "備考:", "備考：",
        "参考:", "参考：", "메모:", "메모：", "아이디어:", "아이디어：", "참고:", "참고：",
    ] {
        if let Some(rest) = raw_body.strip_prefix(jp_memo) {
            return (rest.trim().to_string(), false);
        }
    }

    // Explicit task markers route to Open-Book Task Diary
    let task_ascii_prefixes = ["todo:", "task:", "action:", "next:", "fix:", "check:"];
    if let Some(rest) = strip_prefix_ci(raw_body, &task_ascii_prefixes) {
        return (rest.to_string(), true);
    }
    for jp_task in [
        "タスク:", "タスク：", "やること:", "やること：", "対応:", "対応：",
        "作業:", "作業：", "確認:", "確認：", "할일:", "할일：", "할 일:", "작업:",
    ] {
        if let Some(rest) = raw_body.strip_prefix(jp_task) {
            return (rest.trim().to_string(), true);
        }
    }

    if explicit_task_marker {
        return (raw_body.to_string(), true);
    }

    // Bare URLs route to Sticky Memos so they stay handy for reference
    let low = raw_body.to_ascii_lowercase();
    if low.starts_with("http://") || low.starts_with("https://") {
        return (raw_body.to_string(), false);
    }

    // Heuristic action-verb detection (EN / JA / KO)
    let en_action_starts = [
        "fix ", "add ", "update ", "review ", "check ", "write ", "implement ", "test ",
        "deploy ", "send ", "prepare ", "refactor ", "verify ", "build ", "create ",
        "clean ", "investigate ", "contact ", "schedule ", "buy ", "submit ",
    ];
    if en_action_starts.iter().any(|p| low.starts_with(p)) {
        return (raw_body.to_string(), true);
    }

    let jp_ko_action_ends = [
        "する", "確認", "修正", "作成", "実装", "更新", "テスト", "調査", "送信", "提出",
        "整理", "対応", "検証", "追加", "削除", "予約", "購入", "連絡", "見直す", "直す",
        "하기", "확인", "수정", "작성", "구현", "업데이트", "테스트", "정리", "보내기",
    ];
    if jp_ko_action_ends.iter().any(|suf| raw_body.ends_with(suf)) {
        return (raw_body.to_string(), true);
    }

    (raw_body.to_string(), false)
}

fn clean_display_item(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_CAPTURE_ITEM_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Deterministically parses multi-line brain-dump notes into Task Diary actions and Sticky Memos,
/// automatically redacting lines that contain API keys, tokens, or private keys.
pub fn parse_brain_dump(
    raw: &str,
    custom_title: Option<&str>,
    target: CaptureTarget,
) -> Result<CapturePlan, String> {
    if raw.len() > MAX_CAPTURE_BYTES {
        return Err(format!(
            "Capture payload exceeds maximum size ({MAX_CAPTURE_BYTES} bytes)."
        ));
    }
    if raw.trim().is_empty() {
        return Err("Capture text must be non-empty.".to_string());
    }

    let mut title = custom_title
        .map(clean_display_item)
        .filter(|s| !s.is_empty())
        .unwrap_or_default();
    let mut diary_tasks = Vec::new();
    let mut memo_items = Vec::new();
    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut redacted_secret_lines = 0usize;
    let mut skipped_completed_lines = 0usize;
    let mut skipped_duplicates = 0usize;
    let mut total_input_lines = 0usize;

    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || is_separator_line(trimmed) {
            continue;
        }
        total_input_lines += 1;

        // Security gate: drop any line containing credentials, tokens, or private keys
        if sanitize_clipboard_for_ai(trimmed).is_err() {
            redacted_secret_lines += 1;
            continue;
        }

        if is_completed_checkbox(trimmed) {
            skipped_completed_lines += 1;
            continue;
        }

        // Markdown heading -> capture title if not yet set
        if trimmed.starts_with('#') {
            let heading = clean_display_item(trimmed.trim_start_matches('#').trim());
            if !heading.is_empty() && title.is_empty() {
                title = heading;
            }
            continue;
        }

        let (body, explicit_task) = strip_open_checkbox_or_bullet(trimmed);
        if body.is_empty() {
            continue;
        }
        let (classified_body, is_task_auto) = classify_and_strip_body(body, explicit_task);
        let item = clean_display_item(&classified_body);
        if item.is_empty() {
            continue;
        }

        let dedup_key = item.to_ascii_lowercase();
        if !seen_keys.insert(dedup_key) {
            skipped_duplicates += 1;
            continue;
        }

        let route_to_diary = match target {
            CaptureTarget::Auto => is_task_auto,
            CaptureTarget::Diary => true,
            CaptureTarget::Memos => false,
        };

        if route_to_diary {
            if diary_tasks.len() < MAX_CAPTURE_DIARY_TASKS {
                diary_tasks.push(item);
            }
        } else if memo_items.len() < MAX_CAPTURE_MEMOS {
            memo_items.push(item);
        }
    }

    if title.is_empty() {
        title = "Quick Capture".to_string();
    }

    Ok(CapturePlan {
        target,
        title,
        diary_tasks,
        memo_items,
        redacted_secret_lines,
        skipped_completed_lines,
        skipped_duplicates,
        total_input_lines,
    })
}

/// Applies a parsed `CapturePlan` into the Open-Book Task Diary and Quick Sticky Memos (`memos.json`).
pub fn execute_quick_capture(
    plan: &CapturePlan,
    config_dir: &Path,
    dry_run: bool,
) -> CaptureResult {
    let mut diary_planned_count = plan.diary_tasks.len();
    let mut memos_added_count = plan.memo_items.len();
    let mut skipped_duplicates = plan.skipped_duplicates;
    let mut added_memos = plan.memo_items.clone();
    let mut diary_opened = false;

    if !dry_run {
        if !plan.diary_tasks.is_empty() {
            let _ = crate::task_diary::plan_diary_tasks(&plan.title, &plan.diary_tasks);
            diary_opened = true;
        } else {
            diary_planned_count = 0;
        }

        if !plan.memo_items.is_empty() {
            let store = MemoStore::new(config_dir);
            let existing: HashSet<String> = store
                .list()
                .into_iter()
                .map(|m| m.text.to_ascii_lowercase())
                .collect();
            let mut to_add = Vec::new();
            for m in &plan.memo_items {
                if existing.contains(&m.to_ascii_lowercase()) {
                    skipped_duplicates += 1;
                } else {
                    to_add.push(m.clone());
                }
            }
            let actually_added: Vec<String> = store
                .add_batch(&to_add)
                .map(|items| items.into_iter().map(|m| m.text).collect())
                .unwrap_or_default();
            memos_added_count = actually_added.len();
            added_memos = actually_added;
        } else {
            memos_added_count = 0;
        }
    }

    CaptureResult {
        dry_run,
        target: plan.target,
        title: plan.title.clone(),
        diary_planned_count,
        memos_added_count,
        diary_tasks: plan.diary_tasks.clone(),
        memo_items: added_memos,
        redacted_secret_lines: plan.redacted_secret_lines,
        skipped_completed_lines: plan.skipped_completed_lines,
        skipped_duplicates,
        diary_opened,
    }
}

pub fn capture_result_json(res: &CaptureResult) -> Value {
    json!({
        "dry_run": res.dry_run,
        "target": res.target.as_str(),
        "title": res.title,
        "diary_planned_count": res.diary_planned_count,
        "memos_added_count": res.memos_added_count,
        "diary_tasks": res.diary_tasks,
        "memo_items": res.memo_items,
        "redacted_secret_lines": res.redacted_secret_lines,
        "skipped_completed_lines": res.skipped_completed_lines,
        "skipped_duplicates": res.skipped_duplicates,
        "diary_opened": res.diary_opened,
    })
}

pub fn build_capture_summary_script(res: &CaptureResult, lang: UiLang) -> String {
    let sec_note = if res.redacted_secret_lines > 0 {
        match lang {
            UiLang::Ja => format!("\\n🔒 機密を含む {}行は安全のため自動除外したよ。", res.redacted_secret_lines),
            UiLang::Ko => format!("\\n🔒 민감 정보가 포함된 {}줄은 안전을 위해 자동 제외했어요.", res.redacted_secret_lines),
            UiLang::En => format!("\\n🔒 Automatically redacted {} sensitive line(s) for safety.", res.redacted_secret_lines),
        }
    } else {
        String::new()
    };

    if res.diary_planned_count == 0 && res.memos_added_count == 0 {
        return match lang {
            UiLang::Ja => format!(
                "\\0\\s[6]新規に追加できる項目がなかったよ。{sec_note}\\1\\s[10]重複か完了済みやったかもな！\\e"
            ),
            UiLang::Ko => format!(
                "\\0\\s[6]새로 추가할 항목이 없었어요.{sec_note}\\1\\s[10]이미 등록됐거나 완료된 항목일 수도 있데이!\\e"
            ),
            UiLang::En => format!(
                "\\0\\s[6]No new items to add from that capture.{sec_note}\\1\\s[10]They might already be saved or completed!\\e"
            ),
        };
    }

    let safe_title = res.title.replace('\\', "＼");
    match lang {
        UiLang::Ja => format!(
            "\\0\\s[5]⚡ クイック整理が完了したよ！（{safe_title}）\\n📓 タスクダイアリー: {}件 / 📝 付箋メモ: {}件{sec_note}\\n\\q[📓 ダイアリーを開く,__open_diary__] \\q[📝 メモを見る,__show_memos__]\\1\\s[12]頭の中がスッキリしたな！順番に片付けよか！\\e",
            res.diary_planned_count, res.memos_added_count
        ),
        UiLang::Ko => format!(
            "\\0\\s[5]⚡ 빠른 정리가 끝났어요! ({safe_title})\\n📓 작업 다이어리: {}건 / 📝 퀵 메모: {}건{sec_note}\\n\\q[📓 다이어리 열기,__open_diary__] \\q[📝 메모 보기,__show_memos__]\\1\\s[12]깔끔하게 정리됐데이! 하나씩 처리하자!\\e",
            res.diary_planned_count, res.memos_added_count
        ),
        UiLang::En => format!(
            "\\0\\s[5]⚡ Quick Capture organized! ({safe_title})\\n📓 Task Diary: {} item(s) / 📝 Sticky Memos: {} item(s){sec_note}\\n\\q[📓 Open Diary,__open_diary__] \\q[📝 View Memos,__show_memos__]\\1\\s[12]All sorted! Ready to knock them out!\\e",
            res.diary_planned_count, res.memos_added_count
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mixed_brain_dump_and_redacts_secrets() {
        let fake_tok = ["sk-", "proj-1234567890abcdef123456"].concat();
        let raw = format!(
            "# Sprint Planning\n\
             - [ ] Fix memory cache leak\n\
             - [x] Already finished item\n\
             1. PRの差分を確認\n\
             メモ: 音声しおり機能は次回検討\n\
             https://example.com/rust-ux\n\
             {fake_tok}\n\
             - [ ] Fix memory cache leak\n"
        );
        let plan = parse_brain_dump(&raw, None, CaptureTarget::Auto).expect("parse ok");
        assert_eq!(plan.title, "Sprint Planning");
        assert_eq!(plan.diary_tasks, vec!["Fix memory cache leak", "PRの差分を確認"]);
        assert_eq!(
            plan.memo_items,
            vec!["音声しおり機能は次回検討", "https://example.com/rust-ux"]
        );
        assert_eq!(plan.redacted_secret_lines, 1);
        assert_eq!(plan.skipped_completed_lines, 1);
        assert_eq!(plan.skipped_duplicates, 1);
    }

    #[test]
    fn respects_explicit_target_and_caps() {
        let raw = "アイデア: UIを整理\n一般的な備忘メモ\n";
        let diary_only = parse_brain_dump(raw, Some("Custom"), CaptureTarget::Diary).unwrap();
        assert_eq!(diary_only.title, "Custom");
        assert_eq!(diary_only.diary_tasks.len(), 2);
        assert!(diary_only.memo_items.is_empty());

        let memos_only = parse_brain_dump("- [ ] Write unit tests\n", None, CaptureTarget::Memos).unwrap();
        assert!(memos_only.diary_tasks.is_empty());
        assert_eq!(memos_only.memo_items, vec!["Write unit tests"]);
    }

    #[test]
    fn rejects_oversized_or_empty_payload_and_builds_trilingual_scripts() {
        assert!(parse_brain_dump("   \n ", None, CaptureTarget::Auto).is_err());
        let big = "a".repeat(MAX_CAPTURE_BYTES + 10);
        assert!(parse_brain_dump(&big, None, CaptureTarget::Auto).is_err());

        let res = CaptureResult {
            dry_run: false,
            target: CaptureTarget::Auto,
            title: "Morning Plan".to_string(),
            diary_planned_count: 2,
            memos_added_count: 1,
            diary_tasks: vec!["Task A".to_string(), "Task B".to_string()],
            memo_items: vec!["Idea 1".to_string()],
            redacted_secret_lines: 1,
            skipped_completed_lines: 0,
            skipped_duplicates: 0,
            diary_opened: true,
        };
        assert!(build_capture_summary_script(&res, UiLang::Ja).contains("__open_diary__"));
        assert!(build_capture_summary_script(&res, UiLang::Ko).contains("__show_memos__"));
        assert!(build_capture_summary_script(&res, UiLang::En).contains("redacted 1"));
    }
}
