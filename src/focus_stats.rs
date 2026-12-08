use crate::accessory_utils::sanitize_clipboard_for_ai;
use crate::i18n::UiLang;
use chrono::{Duration as ChronoDuration, Local, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Maximum number of daily focus records retained on disk.
pub const MAX_DAILY_RECORDS: usize = 90;
/// Maximum number of recent completed focus sessions retained on disk.
pub const MAX_RECENT_SESSIONS: usize = 30;
/// Maximum display length of an optional session label.
pub const MAX_SESSION_LABEL_CHARS: usize = 80;
/// Minimum allowed focus session minutes when manually recording via API/MCP.
pub const MIN_FOCUS_MINS: u32 = 1;
/// Maximum allowed focus session minutes when manually recording via API/MCP.
pub const MAX_FOCUS_MINS: u32 = 240;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DailyFocusRecord {
    /// Local calendar date formatted as `YYYY-MM-DD`.
    pub date: String,
    pub sessions: u32,
    pub focus_mins: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FocusSessionRecord {
    pub finished_at: String,
    pub focus_mins: u32,
    #[serde(default)]
    pub label: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FocusStatsData {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub total_sessions: u32,
    #[serde(default)]
    pub total_focus_mins: u32,
    #[serde(default)]
    pub best_streak_days: u32,
    #[serde(default)]
    pub daily: Vec<DailyFocusRecord>,
    #[serde(default)]
    pub recent_sessions: Vec<FocusSessionRecord>,
}

fn default_schema_version() -> u32 {
    1
}

impl Default for FocusStatsData {
    fn default() -> Self {
        Self {
            schema_version: 1,
            total_sessions: 0,
            total_focus_mins: 0,
            best_streak_days: 0,
            daily: Vec::new(),
            recent_sessions: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FocusSummary {
    pub today_date: String,
    pub today_sessions: u32,
    pub today_focus_mins: u32,
    pub current_streak_days: u32,
    pub best_streak_days: u32,
    pub total_sessions: u32,
    pub total_focus_mins: u32,
    pub week_sessions: u32,
    pub week_focus_mins: u32,
    pub last_7_days: Vec<DailyFocusRecord>,
    pub recent_sessions: Vec<FocusSessionRecord>,
}

pub fn sanitize_session_label(raw: Option<&str>) -> String {
    let Some(s) = raw else {
        return String::new();
    };
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if sanitize_clipboard_for_ai(trimmed).is_err() {
        return "[redacted]".to_string();
    }
    trimmed
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_SESSION_LABEL_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Computes the active consecutive focus-day streak as of `today`.
///
/// If today already has at least one completed session, counting starts from `today`.
/// If today has 0 sessions so far, counting starts from `today - 1` so an ongoing daily
/// streak is preserved until the end of the day.
pub fn compute_current_streak_days(daily: &[DailyFocusRecord], today: NaiveDate) -> u32 {
    let active_dates: HashSet<NaiveDate> = daily
        .iter()
        .filter(|d| d.sessions > 0)
        .filter_map(|d| NaiveDate::parse_from_str(&d.date, "%Y-%m-%d").ok())
        .collect();

    let mut cursor = if active_dates.contains(&today) {
        today
    } else {
        let yesterday = today - ChronoDuration::days(1);
        if active_dates.contains(&yesterday) {
            yesterday
        } else {
            return 0;
        }
    };

    let mut streak: u32 = 0;
    while active_dates.contains(&cursor) {
        streak = streak.saturating_add(1);
        cursor -= ChronoDuration::days(1);
    }
    streak
}

/// Computes the longest consecutive focus-day run in `daily`, preserving `prev_best`.
pub fn compute_best_streak_days(daily: &[DailyFocusRecord], prev_best: u32) -> u32 {
    let mut dates: Vec<NaiveDate> = daily
        .iter()
        .filter(|d| d.sessions > 0)
        .filter_map(|d| NaiveDate::parse_from_str(&d.date, "%Y-%m-%d").ok())
        .collect();
    if dates.is_empty() {
        return prev_best;
    }
    dates.sort_unstable();
    dates.dedup();

    let mut best = prev_best;
    let mut run: u32 = 1;
    best = best.max(run);
    for pair in dates.windows(2) {
        if pair[1] == pair[0] + ChronoDuration::days(1) {
            run = run.saturating_add(1);
        } else {
            run = 1;
        }
        best = best.max(run);
    }
    best
}

pub fn record_focus_session_at(
    data: &mut FocusStatsData,
    date: NaiveDate,
    finished_at: &str,
    focus_mins: u32,
    label: Option<&str>,
) {
    let clamped_mins = focus_mins.clamp(MIN_FOCUS_MINS, MAX_FOCUS_MINS);
    let date_key = date.format("%Y-%m-%d").to_string();
    let safe_label = sanitize_session_label(label);

    data.total_sessions = data.total_sessions.saturating_add(1);
    data.total_focus_mins = data.total_focus_mins.saturating_add(clamped_mins);

    if let Some(entry) = data.daily.iter_mut().find(|d| d.date == date_key) {
        entry.sessions = entry.sessions.saturating_add(1);
        entry.focus_mins = entry.focus_mins.saturating_add(clamped_mins);
    } else {
        data.daily.push(DailyFocusRecord {
            date: date_key,
            sessions: 1,
            focus_mins: clamped_mins,
        });
    }

    data.daily.sort_by(|a, b| a.date.cmp(&b.date));
    if data.daily.len() > MAX_DAILY_RECORDS {
        let excess = data.daily.len() - MAX_DAILY_RECORDS;
        data.daily.drain(0..excess);
    }

    data.recent_sessions.insert(
        0,
        FocusSessionRecord {
            finished_at: finished_at.to_string(),
            focus_mins: clamped_mins,
            label: safe_label,
        },
    );
    data.recent_sessions.truncate(MAX_RECENT_SESSIONS);

    data.best_streak_days = compute_best_streak_days(&data.daily, data.best_streak_days);
}

pub fn summarize_at(data: &FocusStatsData, today: NaiveDate) -> FocusSummary {
    let today_date = today.format("%Y-%m-%d").to_string();
    let (today_sessions, today_focus_mins) = data
        .daily
        .iter()
        .find(|d| d.date == today_date)
        .map(|d| (d.sessions, d.focus_mins))
        .unwrap_or((0, 0));

    let current_streak_days = compute_current_streak_days(&data.daily, today);
    let best_streak_days =
        compute_best_streak_days(&data.daily, data.best_streak_days).max(current_streak_days);

    let mut last_7_days = Vec::with_capacity(7);
    let mut week_sessions: u32 = 0;
    let mut week_focus_mins: u32 = 0;
    for offset in (0..7).rev() {
        let d = today - ChronoDuration::days(offset);
        let key = d.format("%Y-%m-%d").to_string();
        let rec = data
            .daily
            .iter()
            .find(|e| e.date == key)
            .cloned()
            .unwrap_or(DailyFocusRecord {
                date: key,
                sessions: 0,
                focus_mins: 0,
            });
        week_sessions = week_sessions.saturating_add(rec.sessions);
        week_focus_mins = week_focus_mins.saturating_add(rec.focus_mins);
        last_7_days.push(rec);
    }

    FocusSummary {
        today_date,
        today_sessions,
        today_focus_mins,
        current_streak_days,
        best_streak_days,
        total_sessions: data.total_sessions,
        total_focus_mins: data.total_focus_mins,
        week_sessions,
        week_focus_mins,
        last_7_days,
        recent_sessions: data.recent_sessions.iter().take(10).cloned().collect(),
    }
}

pub fn default_focus_stats_path() -> PathBuf {
    if let Ok(custom) = std::env::var("NANIKAAI_FOCUS_STATS_PATH") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".nanikaai").join("focus_stats.json")
}

pub fn load_focus_stats_from_path(path: &Path) -> FocusStatsData {
    let Ok(raw) = fs::read_to_string(path) else {
        return FocusStatsData::default();
    };
    serde_json::from_str::<FocusStatsData>(&raw).unwrap_or_default()
}

/// Persists `FocusStatsData` atomically, skipping disk I/O if serialized bytes are identical.
pub fn save_focus_stats_to_path(path: &Path, data: &FocusStatsData) -> Result<bool, String> {
    let serialized = serde_json::to_string_pretty(data).map_err(|e| e.to_string())?;
    if let Ok(existing) = fs::read_to_string(path) {
        if existing == serialized {
            return Ok(false);
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp_path = path.with_extension("json.tmp");
    fs::write(&tmp_path, serialized.as_bytes()).map_err(|e| e.to_string())?;
    if let Err(rename_err) = fs::rename(&tmp_path, path) {
        // On Windows, rename fails when the target file already exists.
        let _ = fs::remove_file(path);
        fs::rename(&tmp_path, path).map_err(|e| format!("{rename_err}; retry failed: {e}"))?;
    }
    Ok(true)
}

struct FocusStatsStore {
    loaded_path: Option<PathBuf>,
    data: FocusStatsData,
}

impl FocusStatsStore {
    fn ensure_loaded(&mut self) -> PathBuf {
        let target = default_focus_stats_path();
        if self.loaded_path.as_ref() != Some(&target) {
            self.data = load_focus_stats_from_path(&target);
            self.loaded_path = Some(target.clone());
        }
        target
    }
}

static FOCUS_STATS_STORE: OnceLock<Mutex<FocusStatsStore>> = OnceLock::new();

fn store() -> &'static Mutex<FocusStatsStore> {
    FOCUS_STATS_STORE.get_or_init(|| {
        Mutex::new(FocusStatsStore {
            loaded_path: None,
            data: FocusStatsData::default(),
        })
    })
}

pub fn current_focus_summary() -> FocusSummary {
    let mut guard = store().lock().unwrap_or_else(|e| e.into_inner());
    let _ = guard.ensure_loaded();
    let today = Local::now().date_naive();
    summarize_at(&guard.data, today)
}

pub fn record_focus_session(focus_mins: u32, label: Option<&str>) -> FocusSummary {
    let mut guard = store().lock().unwrap_or_else(|e| e.into_inner());
    let path = guard.ensure_loaded();
    let now = Local::now();
    let today = now.date_naive();
    let finished_at = now.format("%Y-%m-%d %H:%M").to_string();
    record_focus_session_at(&mut guard.data, today, &finished_at, focus_mins, label);
    let _ = save_focus_stats_to_path(&path, &guard.data);
    summarize_at(&guard.data, today)
}

pub fn reset_focus_stats() -> FocusSummary {
    let mut guard = store().lock().unwrap_or_else(|e| e.into_inner());
    let path = guard.ensure_loaded();
    guard.data = FocusStatsData::default();
    let _ = save_focus_stats_to_path(&path, &guard.data);
    let today = Local::now().date_naive();
    summarize_at(&guard.data, today)
}

pub fn focus_summary_json(summary: &FocusSummary) -> Value {
    json!({
        "today_date": summary.today_date,
        "today_sessions": summary.today_sessions,
        "today_focus_mins": summary.today_focus_mins,
        "current_streak_days": summary.current_streak_days,
        "best_streak_days": summary.best_streak_days,
        "total_sessions": summary.total_sessions,
        "total_focus_mins": summary.total_focus_mins,
        "week_sessions": summary.week_sessions,
        "week_focus_mins": summary.week_focus_mins,
        "last_7_days": summary.last_7_days,
        "recent_sessions": summary.recent_sessions,
        "markdown": format_focus_markdown(summary),
    })
}

pub fn format_focus_compact_label(summary: &FocusSummary, lang: UiLang) -> String {
    match lang {
        UiLang::Ja => format!(
            "今日 {}回 ({}分) · 連続{}日 · 週計{}分",
            summary.today_sessions,
            summary.today_focus_mins,
            summary.current_streak_days,
            summary.week_focus_mins
        ),
        UiLang::Ko => format!(
            "오늘 {}회 ({}분) · 연속 {}일 · 주간 {}분",
            summary.today_sessions,
            summary.today_focus_mins,
            summary.current_streak_days,
            summary.week_focus_mins
        ),
        UiLang::En => format!(
            "Today {} ({}m) · Streak {}d · 7d {}m",
            summary.today_sessions,
            summary.today_focus_mins,
            summary.current_streak_days,
            summary.week_focus_mins
        ),
    }
}

pub fn format_7day_sparkbar(last_7_days: &[DailyFocusRecord]) -> String {
    last_7_days
        .iter()
        .map(|d| match d.sessions {
            0 => '□',
            1 => '▪',
            2..=3 => '◼',
            _ => '■',
        })
        .collect()
}

pub fn format_focus_markdown(summary: &FocusSummary) -> String {
    let mut out = String::with_capacity(512);
    out.push_str("# NanikaAi Focus Report\n\n");
    out.push_str(&format!("- Date: {}\n", summary.today_date));
    out.push_str(&format!(
        "- Today: {} session(s), {} min\n",
        summary.today_sessions, summary.today_focus_mins
    ));
    out.push_str(&format!(
        "- Streak: {} day(s) (Best: {} day(s))\n",
        summary.current_streak_days, summary.best_streak_days
    ));
    out.push_str(&format!(
        "- Last 7 Days: {} session(s), {} min (`{}`)\n",
        summary.week_sessions,
        summary.week_focus_mins,
        format_7day_sparkbar(&summary.last_7_days)
    ));
    out.push_str(&format!(
        "- All-Time Total: {} session(s), {} min\n\n",
        summary.total_sessions, summary.total_focus_mins
    ));
    out.push_str("| Date | Sessions | Focus (min) |\n| :--- | ---: | ---: |\n");
    for d in &summary.last_7_days {
        out.push_str(&format!(
            "| {} | {} | {} |\n",
            d.date, d.sessions, d.focus_mins
        ));
    }
    if !summary.recent_sessions.is_empty() {
        out.push_str("\n## Recent Sessions\n");
        for s in summary.recent_sessions.iter().take(5) {
            if s.label.is_empty() {
                out.push_str(&format!("- {} ({} min)\n", s.finished_at, s.focus_mins));
            } else {
                out.push_str(&format!(
                    "- {} ({} min) — {}\n",
                    s.finished_at, s.focus_mins, s.label
                ));
            }
        }
    }
    out
}

pub fn build_focus_report_script(summary: &FocusSummary, lang: UiLang) -> String {
    let spark = format_7day_sparkbar(&summary.last_7_days);
    match lang {
        UiLang::Ja => {
            let cheer = if summary.current_streak_days >= 3 {
                "すごいペースだね！"
            } else if summary.today_sessions > 0 {
                "いい調子だよ！"
            } else {
                "最初の1セットから始めてみよっか！"
            };
            format!(
                "\\0\\s[5]📊 集中レポートだよ！（{cheer}）\\n今日: {}回（{}分） / 連続: {}日（最長{}日）\\n直近7日: [{spark}] {}回・{}分\\n\\q[🍅 集中タイマーを開始,__pomo_start__]\\1\\s[12]コツコツ積み上げが一番効くで！累計{}分や！\\e",
                summary.today_sessions,
                summary.today_focus_mins,
                summary.current_streak_days,
                summary.best_streak_days,
                summary.week_sessions,
                summary.week_focus_mins,
                summary.total_focus_mins
            )
        }
        UiLang::Ko => {
            let cheer = if summary.current_streak_days >= 3 {
                "엄청난 페이스예요!"
            } else if summary.today_sessions > 0 {
                "좋은 흐름이에요!"
            } else {
                "첫 1세트부터 가볍게 시작해 볼까요!"
            };
            format!(
                "\\0\\s[5]📊 집중 리포트예요! ({cheer})\\n오늘: {}회 ({}분) / 연속: {}일 (최장 {}일)\\n최근 7일: [{spark}] {}회 · {}분\\n\\q[🍅 집중 타이머 시작,__pomo_start__]\\1\\s[12]꾸준함이 최고데이! 누적 {}분이다!\\e",
                summary.today_sessions,
                summary.today_focus_mins,
                summary.current_streak_days,
                summary.best_streak_days,
                summary.week_sessions,
                summary.week_focus_mins,
                summary.total_focus_mins
            )
        }
        UiLang::En => {
            let cheer = if summary.current_streak_days >= 3 {
                "Awesome momentum!"
            } else if summary.today_sessions > 0 {
                "Great rhythm today!"
            } else {
                "Let's kick off your first focus block!"
            };
            format!(
                "\\0\\s[5]📊 Focus Report ({cheer})\\nToday: {} session(s) ({}m) / Streak: {}d (Best {}d)\\nLast 7d: [{spark}] {} sessions · {}m\\n\\q[🍅 Start Focus Timer,__pomo_start__]\\1\\s[12]Consistency wins! All-time total: {}m!\\e",
                summary.today_sessions,
                summary.today_focus_mins,
                summary.current_streak_days,
                summary.best_streak_days,
                summary.week_sessions,
                summary.week_focus_mins,
                summary.total_focus_mins
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("valid date")
    }

    #[test]
    fn streak_counts_consecutive_days_and_preserves_yesterday_grace() {
        let mut data = FocusStatsData::default();
        record_focus_session_at(&mut data, d(2026, 12, 6), "2026-12-06 10:00", 25, Some("Docs"));
        record_focus_session_at(&mut data, d(2026, 12, 7), "2026-12-07 14:00", 50, None);
        record_focus_session_at(&mut data, d(2026, 12, 8), "2026-12-08 09:30", 25, Some("Rust"));

        // On Dec 9 before today's first session, streak from Dec 6..8 (3 days) is preserved
        let before_today = summarize_at(&data, d(2026, 12, 9));
        assert_eq!(before_today.today_sessions, 0);
        assert_eq!(before_today.current_streak_days, 3);
        assert_eq!(before_today.best_streak_days, 3);
        assert_eq!(before_today.last_7_days.len(), 7);

        // Recording a session on Dec 9 extends the streak to 4 days
        record_focus_session_at(&mut data, d(2026, 12, 9), "2026-12-09 01:30", 25, Some("Spec"));
        let after_today = summarize_at(&data, d(2026, 12, 9));
        assert_eq!(after_today.today_sessions, 1);
        assert_eq!(after_today.today_focus_mins, 25);
        assert_eq!(after_today.current_streak_days, 4);
        assert_eq!(after_today.best_streak_days, 4);
        assert_eq!(after_today.total_sessions, 4);
        assert_eq!(after_today.total_focus_mins, 125);

        // Skipping Dec 10 resets current streak on Dec 11, while preserving best_streak_days=4
        let after_gap = summarize_at(&data, d(2026, 12, 11));
        assert_eq!(after_gap.current_streak_days, 0);
        assert_eq!(after_gap.best_streak_days, 4);
    }

    #[test]
    fn enforces_retention_caps_and_redacts_secrets_in_label() {
        let mut data = FocusStatsData::default();
        let start = d(2026, 6, 1);
        for i in 0..105i64 {
            let day = start + ChronoDuration::days(i);
            record_focus_session_at(&mut data, day, "2026-06-01 12:00", 25, Some("Deep work"));
        }
        assert_eq!(data.daily.len(), MAX_DAILY_RECORDS);
        assert_eq!(data.recent_sessions.len(), MAX_RECENT_SESSIONS);

        let fake_secret = ["sk-", "proj-1234567890abcdef123456"].concat();
        let safe = sanitize_session_label(Some(&fake_secret));
        assert_eq!(safe, "[redacted]");
        assert!(!safe.contains("1234567890abcdef"));
    }

    #[test]
    fn atomic_save_roundtrip_and_dirty_skip() {
        let dir = std::env::temp_dir().join(format!(
            "nanikaai_focus_test_{}",
            std::process::id()
        ));
        let path = dir.join("focus_stats.json");
        let _ = fs::remove_file(&path);

        let mut data = FocusStatsData::default();
        record_focus_session_at(&mut data, d(2026, 12, 9), "2026-12-09 01:10", 25, Some("Coding"));

        let wrote_first = save_focus_stats_to_path(&path, &data).expect("first write ok");
        assert!(wrote_first);
        let wrote_second = save_focus_stats_to_path(&path, &data).expect("second write ok");
        assert!(!wrote_second, "unchanged payload should skip redundant disk I/O");

        let loaded = load_focus_stats_from_path(&path);
        assert_eq!(loaded, data);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn markdown_and_dialogue_report_format_cleanly() {
        let mut data = FocusStatsData::default();
        record_focus_session_at(&mut data, d(2026, 12, 9), "2026-12-09 01:15", 25, Some("UI Polish"));
        let summary = summarize_at(&data, d(2026, 12, 9));

        let md = format_focus_markdown(&summary);
        assert!(md.contains("# NanikaAi Focus Report"));
        assert!(md.contains("UI Polish"));
        assert!(md.contains("2026-12-09"));

        let ja = build_focus_report_script(&summary, UiLang::Ja);
        let ko = build_focus_report_script(&summary, UiLang::Ko);
        let en = build_focus_report_script(&summary, UiLang::En);
        assert!(ja.contains("__pomo_start__") && ja.contains("連続: 1日"));
        assert!(ko.contains("__pomo_start__") && ko.contains("연속: 1일"));
        assert!(en.contains("__pomo_start__") && en.contains("Streak: 1d"));
    }
}
