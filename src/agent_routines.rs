use crate::agent_secretary::{
    self, AgentBoardSnapshot, MissionStatus, SecretaryPreset,
};
use crate::i18n::UiLang;
use crate::morning_briefing;
use chrono::{Datelike, Local, Timelike, Weekday};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

static ROUTINES_MASTER_HINT: AtomicBool = AtomicBool::new(false);

/// Lock-free O(1) hint indicating whether the opt-in routine scheduler is enabled.
/// Updated automatically whenever routines are loaded or saved.
pub fn is_master_enabled_fast() -> bool {
    ROUTINES_MASTER_HINT.load(Ordering::Relaxed)
}

pub const MAX_ROUTINES: usize = 12;
pub const MAX_ROUTINE_RUN_LOGS: usize = 30;
/// Catch-up deferral window in minutes (if a routine was deferred during focus/fullscreen/quiet mode).
pub const MAX_CATCHUP_WINDOW_MINS: i32 = 180;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutineCadence {
    Daily,
    Weekdays,
    WeeklyMon,
    WeeklyTue,
    WeeklyWed,
    WeeklyThu,
    WeeklyFri,
    WeeklySat,
    WeeklySun,
}

impl RoutineCadence {
    pub fn id(self) -> &'static str {
        match self {
            RoutineCadence::Daily => "daily",
            RoutineCadence::Weekdays => "weekdays",
            RoutineCadence::WeeklyMon => "weekly_mon",
            RoutineCadence::WeeklyTue => "weekly_tue",
            RoutineCadence::WeeklyWed => "weekly_wed",
            RoutineCadence::WeeklyThu => "weekly_thu",
            RoutineCadence::WeeklyFri => "weekly_fri",
            RoutineCadence::WeeklySat => "weekly_sat",
            RoutineCadence::WeeklySun => "weekly_sun",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "daily" | "everyday" | "매일" | "毎日" => Some(RoutineCadence::Daily),
            "weekdays" | "weekday" | "mon-fri" | "평일" | "平日" => Some(RoutineCadence::Weekdays),
            "weekly_mon" | "mon" | "monday" | "월" | "月" => Some(RoutineCadence::WeeklyMon),
            "weekly_tue" | "tue" | "tuesday" | "화" | "火" => Some(RoutineCadence::WeeklyTue),
            "weekly_wed" | "wed" | "wednesday" | "수" | "水" => Some(RoutineCadence::WeeklyWed),
            "weekly_thu" | "thu" | "thursday" | "목" | "木" => Some(RoutineCadence::WeeklyThu),
            "weekly_fri" | "fri" | "friday" | "weekly" | "금" | "金" => {
                Some(RoutineCadence::WeeklyFri)
            }
            "weekly_sat" | "sat" | "saturday" | "토" | "土" => Some(RoutineCadence::WeeklySat),
            "weekly_sun" | "sun" | "sunday" | "일" | "日" => Some(RoutineCadence::WeeklySun),
            _ => None,
        }
    }

    pub fn matches_weekday(self, wd: Weekday) -> bool {
        match self {
            RoutineCadence::Daily => true,
            RoutineCadence::Weekdays => matches!(
                wd,
                Weekday::Mon | Weekday::Tue | Weekday::Wed | Weekday::Thu | Weekday::Fri
            ),
            RoutineCadence::WeeklyMon => wd == Weekday::Mon,
            RoutineCadence::WeeklyTue => wd == Weekday::Tue,
            RoutineCadence::WeeklyWed => wd == Weekday::Wed,
            RoutineCadence::WeeklyThu => wd == Weekday::Thu,
            RoutineCadence::WeeklyFri => wd == Weekday::Fri,
            RoutineCadence::WeeklySat => wd == Weekday::Sat,
            RoutineCadence::WeeklySun => wd == Weekday::Sun,
        }
    }

    pub fn label(self, lang: UiLang) -> &'static str {
        match (self, lang) {
            (RoutineCadence::Daily, UiLang::Ko) => "매일",
            (RoutineCadence::Daily, UiLang::Ja) => "毎日",
            (RoutineCadence::Daily, UiLang::En) => "Daily",
            (RoutineCadence::Weekdays, UiLang::Ko) => "평일",
            (RoutineCadence::Weekdays, UiLang::Ja) => "平日",
            (RoutineCadence::Weekdays, UiLang::En) => "Weekdays",
            (RoutineCadence::WeeklyMon, UiLang::Ko) => "매주 월",
            (RoutineCadence::WeeklyMon, UiLang::Ja) => "毎週月",
            (RoutineCadence::WeeklyMon, UiLang::En) => "Mon",
            (RoutineCadence::WeeklyTue, UiLang::Ko) => "매주 화",
            (RoutineCadence::WeeklyTue, UiLang::Ja) => "毎週火",
            (RoutineCadence::WeeklyTue, UiLang::En) => "Tue",
            (RoutineCadence::WeeklyWed, UiLang::Ko) => "매주 수",
            (RoutineCadence::WeeklyWed, UiLang::Ja) => "毎週水",
            (RoutineCadence::WeeklyWed, UiLang::En) => "Wed",
            (RoutineCadence::WeeklyThu, UiLang::Ko) => "매주 목",
            (RoutineCadence::WeeklyThu, UiLang::Ja) => "毎週木",
            (RoutineCadence::WeeklyThu, UiLang::En) => "Thu",
            (RoutineCadence::WeeklyFri, UiLang::Ko) => "매주 금",
            (RoutineCadence::WeeklyFri, UiLang::Ja) => "毎週金",
            (RoutineCadence::WeeklyFri, UiLang::En) => "Fri",
            (RoutineCadence::WeeklySat, UiLang::Ko) => "매주 토",
            (RoutineCadence::WeeklySat, UiLang::Ja) => "毎週土",
            (RoutineCadence::WeeklySat, UiLang::En) => "Sat",
            (RoutineCadence::WeeklySun, UiLang::Ko) => "매주 일",
            (RoutineCadence::WeeklySun, UiLang::Ja) => "毎週日",
            (RoutineCadence::WeeklySun, UiLang::En) => "Sun",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduledRoutine {
    pub id: String,
    pub title: String,
    pub preset: SecretaryPreset,
    pub cadence: RoutineCadence,
    pub hour: u8,
    pub minute: u8,
    pub enabled: bool,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub last_run_date: Option<String>,
    #[serde(default)]
    pub last_run_status: Option<String>,
}

impl ScheduledRoutine {
    pub fn time_hhmm(&self) -> String {
        format!("{:02}:{:02}", self.hour.min(23), self.minute.min(59))
    }

    pub fn display_title(&self, lang: UiLang) -> String {
        if !self.builtin {
            return self.title.clone();
        }
        match (self.id.as_str(), lang) {
            ("morning_routine", UiLang::Ko) => "아침 브리핑·할 일 정리".to_string(),
            ("morning_routine", UiLang::Ja) => "朝のブリーフィング・タスク整理".to_string(),
            ("morning_routine", UiLang::En) => "Morning Briefing & Prep".to_string(),
            ("midday_notes_audit", UiLang::Ko) => "로컬 지식 노트 점검".to_string(),
            ("midday_notes_audit", UiLang::Ja) => "ローカル知識ノート点検".to_string(),
            ("midday_notes_audit", UiLang::En) => "Local Notes Index Audit".to_string(),
            ("evening_wrapup", UiLang::Ko) => "퇴근 전 일일 마감 정리".to_string(),
            ("evening_wrapup", UiLang::Ja) => "業務終了・1日の締め整理".to_string(),
            ("evening_wrapup", UiLang::En) => "Evening Daily Wrap-up".to_string(),
            ("weekly_review", UiLang::Ko) => "주간 집중·할 일 회고".to_string(),
            ("weekly_review", UiLang::Ja) => "週次フォーカス・タスク振り返り".to_string(),
            ("weekly_review", UiLang::En) => "Weekly Focus & Task Review".to_string(),
            _ => self.title.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RoutineRunLog {
    pub timestamp: String,
    pub routine_id: String,
    pub trigger: String,
    pub status: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RoutineStoreData {
    /// Opt-in master switch (default: false — zero unrequested interruptions).
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_routines")]
    pub routines: Vec<ScheduledRoutine>,
    #[serde(default)]
    pub recent_runs: Vec<RoutineRunLog>,
}

impl Default for RoutineStoreData {
    fn default() -> Self {
        Self {
            enabled: false,
            routines: default_routines(),
            recent_runs: Vec::new(),
        }
    }
}

pub fn default_routines() -> Vec<ScheduledRoutine> {
    vec![
        ScheduledRoutine {
            id: "morning_routine".to_string(),
            title: "Morning Briefing & Prep".to_string(),
            preset: SecretaryPreset::MorningPrep,
            cadence: RoutineCadence::Daily,
            hour: 8,
            minute: 30,
            enabled: true,
            builtin: true,
            last_run_date: None,
            last_run_status: None,
        },
        ScheduledRoutine {
            id: "midday_notes_audit".to_string(),
            title: "Local Notes Index Audit".to_string(),
            preset: SecretaryPreset::KnowledgeAudit,
            cadence: RoutineCadence::Weekdays,
            hour: 13,
            minute: 30,
            enabled: true,
            builtin: true,
            last_run_date: None,
            last_run_status: None,
        },
        ScheduledRoutine {
            id: "evening_wrapup".to_string(),
            title: "Evening Daily Wrap-up".to_string(),
            preset: SecretaryPreset::DailyWrapup,
            cadence: RoutineCadence::Weekdays,
            hour: 18,
            minute: 30,
            enabled: true,
            builtin: true,
            last_run_date: None,
            last_run_status: None,
        },
        ScheduledRoutine {
            id: "weekly_review".to_string(),
            title: "Weekly Focus & Task Review".to_string(),
            preset: SecretaryPreset::DailyWrapup,
            cadence: RoutineCadence::WeeklyFri,
            hour: 17,
            minute: 0,
            enabled: false,
            builtin: true,
            last_run_date: None,
            last_run_status: None,
        },
    ]
}

pub fn routine_store_path(config_dir: &Path) -> PathBuf {
    config_dir.join("agent_routines.json")
}

pub fn sanitize_routine_id(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed.len() > 36 {
        return Err("Routine id must be 1..=36 ASCII characters.".to_string());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
    {
        return Err("Routine id may only contain a-z, 0-9, '_', '-'.".to_string());
    }
    Ok(trimmed)
}

pub fn parse_hhmm(raw: &str) -> Result<(u8, u8), String> {
    let mut parts = raw.trim().split(':');
    let h_str = parts.next().ok_or_else(|| "Expected HH:MM time format.".to_string())?;
    let m_str = parts.next().ok_or_else(|| "Expected HH:MM time format.".to_string())?;
    if parts.next().is_some() {
        return Err("Expected HH:MM time format.".to_string());
    }
    let hour: u8 = h_str
        .parse()
        .map_err(|_| format!("Invalid hour '{h_str}' (expected 0..=23)"))?;
    let minute: u8 = m_str
        .parse()
        .map_err(|_| format!("Invalid minute '{m_str}' (expected 0..=59)"))?;
    validate_hour_minute(hour, minute)?;
    Ok((hour, minute))
}

pub fn validate_hour_minute(hour: u8, minute: u8) -> Result<(), String> {
    if hour > 23 {
        return Err(format!("Invalid hour '{hour}' (expected 0..=23)"));
    }
    if minute > 59 {
        return Err(format!("Invalid minute '{minute}' (expected 0..=59)"));
    }
    Ok(())
}

pub fn load_routine_store(config_dir: &Path) -> RoutineStoreData {
    let path = routine_store_path(config_dir);
    let Ok(raw) = fs::read_to_string(path) else {
        return RoutineStoreData::default();
    };
    let mut data: RoutineStoreData = serde_json::from_str(&raw).unwrap_or_default();
    if data.routines.is_empty() {
        data.routines = default_routines();
    }
    data.routines.truncate(MAX_ROUTINES);
    for r in &mut data.routines {
        r.hour = r.hour.min(23);
        r.minute = r.minute.min(59);
    }
    data.recent_runs.truncate(MAX_ROUTINE_RUN_LOGS);
    ROUTINES_MASTER_HINT.store(data.enabled, Ordering::Relaxed);
    data
}

pub fn save_routine_store(config_dir: &Path, data: &RoutineStoreData) -> Result<bool, String> {
    ROUTINES_MASTER_HINT.store(data.enabled, Ordering::Relaxed);
    fs::create_dir_all(config_dir).map_err(|e| format!("create routines dir failed: {e}"))?;
    let mut clean = data.clone();
    clean.routines.truncate(MAX_ROUTINES);
    clean.recent_runs.truncate(MAX_ROUTINE_RUN_LOGS);
    let payload = serde_json::to_string_pretty(&clean)
        .map_err(|e| format!("serialize routines failed: {e}"))?;
    let dst = routine_store_path(config_dir);
    if fs::read(&dst).ok().as_deref() == Some(payload.as_bytes()) {
        return Ok(false);
    }
    let tmp = config_dir.join("agent_routines.json.tmp");
    fs::write(&tmp, payload.as_bytes()).map_err(|e| format!("write routines tmp failed: {e}"))?;
    if fs::rename(&tmp, &dst).is_err() {
        let _ = fs::remove_file(&dst);
        fs::rename(&tmp, &dst).map_err(|e| format!("commit routines file failed: {e}"))?;
    }
    Ok(true)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoutineTickDecision {
    None,
    Deferred { routine_id: String },
    Due { routine_id: String },
}

/// Deterministic scheduler evaluator: checks whether any enabled routine is due today
/// (within `[scheduled_min, scheduled_min + MAX_CATCHUP_WINDOW_MINS]`) and has not yet run today.
pub fn evaluate_due_routine(
    store: &RoutineStoreData,
    today_iso: &str,
    weekday: Weekday,
    now_hour: u8,
    now_minute: u8,
    suppressed: bool,
) -> RoutineTickDecision {
    if !store.enabled {
        return RoutineTickDecision::None;
    }
    let now_total = (now_hour as i32) * 60 + (now_minute as i32);
    for r in &store.routines {
        if !r.enabled || !r.cadence.matches_weekday(weekday) {
            continue;
        }
        if r.last_run_date.as_deref() == Some(today_iso) {
            continue;
        }
        let sched_total = (r.hour as i32) * 60 + (r.minute as i32);
        let delta = now_total - sched_total;
        if (0..=MAX_CATCHUP_WINDOW_MINS).contains(&delta) {
            return if suppressed {
                RoutineTickDecision::Deferred {
                    routine_id: r.id.clone(),
                }
            } else {
                RoutineTickDecision::Due {
                    routine_id: r.id.clone(),
                }
            };
        }
    }
    RoutineTickDecision::None
}

/// Execute a scheduled routine immediately by ID, driving the Chalkboard & Engineer Mode,
/// and recording the run in `agent_routines.json`.
pub fn execute_routine_by_id(
    config_dir: &Path,
    routine_id: &str,
    trigger: &str,
    clipboard_text: Option<&str>,
    knowledge_folders: &[String],
    lang: UiLang,
    persist: bool,
) -> Result<(RoutineStoreData, AgentBoardSnapshot, String), String> {
    let mut store = load_routine_store(config_dir);
    let idx = store
        .routines
        .iter()
        .position(|r| r.id.eq_ignore_ascii_case(routine_id.trim()))
        .ok_or_else(|| format!("Routine '{routine_id}' not found."))?;
    let routine = store.routines[idx].clone();

    let snap = agent_secretary::run_secretary_preset(
        routine.preset,
        config_dir,
        clipboard_text,
        knowledge_folders,
        lang,
    );

    let now = Local::now();
    let today_iso = format!("{:04}-{:02}-{:02}", now.year(), now.month(), now.day());
    let stamp = now.format("%Y-%m-%d %H:%M").to_string();
    let status_tag = match snap.mission.status {
        MissionStatus::WaitingApproval => "waiting_approval",
        MissionStatus::Completed => "completed",
        MissionStatus::Failed => "failed",
        MissionStatus::Cancelled => "cancelled",
        _ => "running",
    };
    let summary_raw = snap
        .mission
        .summary_lines
        .first()
        .cloned()
        .unwrap_or_else(|| routine.display_title(lang));
    let safe_summary = agent_secretary::redact_agent_secrets(&summary_raw);

    if let Some(slot) = store.routines.get_mut(idx) {
        slot.last_run_date = Some(today_iso);
        slot.last_run_status = Some(status_tag.to_string());
    }
    store.recent_runs.insert(
        0,
        RoutineRunLog {
            timestamp: stamp,
            routine_id: routine.id.clone(),
            trigger: trigger.to_string(),
            status: status_tag.to_string(),
            summary: safe_summary,
        },
    );
    store.recent_runs.truncate(MAX_ROUTINE_RUN_LOGS);
    if persist {
        let _ = save_routine_store(config_dir, &store);
    }
    let inbox_sev = match snap.mission.status {
        MissionStatus::WaitingApproval => crate::agent_inbox::InboxSeverity::PendingApproval,
        MissionStatus::Failed => crate::agent_inbox::InboxSeverity::Error,
        _ => crate::agent_inbox::InboxSeverity::Completed,
    };
    let _ = crate::agent_inbox::push_global_inbox_item(
        crate::agent_inbox::InboxSource::Routine,
        inbox_sev,
        &routine.display_title(lang),
        &store
            .recent_runs
            .first()
            .map(|r| r.summary.as_str())
            .unwrap_or(""),
        "/routines",
    );

    let script = build_routine_fired_script(&routine, &snap, trigger, lang);
    Ok((store, snap, script))
}

/// Evaluate current local clock and run any single due routine if not suppressed.
pub fn poll_and_run_due_routine(
    config_dir: &Path,
    suppressed: bool,
    clipboard_text: Option<&str>,
    knowledge_folders: &[String],
    lang: UiLang,
    persist: bool,
) -> Option<(RoutineStoreData, AgentBoardSnapshot, String)> {
    let store = load_routine_store(config_dir);
    if !store.enabled {
        return None;
    }
    let now = Local::now();
    let today_iso = format!("{:04}-{:02}-{:02}", now.year(), now.month(), now.day());
    match evaluate_due_routine(
        &store,
        &today_iso,
        now.weekday(),
        now.hour() as u8,
        now.minute() as u8,
        suppressed,
    ) {
        RoutineTickDecision::Due { routine_id } => execute_routine_by_id(
            config_dir,
            &routine_id,
            "scheduled",
            clipboard_text,
            knowledge_folders,
            lang,
            persist,
        )
        .ok(),
        _ => None,
    }
}

pub fn build_routine_fired_script(
    routine: &ScheduledRoutine,
    snap: &AgentBoardSnapshot,
    trigger: &str,
    lang: UiLang,
) -> String {
    let esc = morning_briefing::escape_sakura_plain;
    let rtitle = esc(&routine.display_title(lang));
    let is_auto = trigger == "scheduled";
    if let Some(ref pend) = snap.mission.pending_approval {
        let sum = esc(&pend.summary);
        match lang {
            UiLang::Ko => format!(
                "\\0\\s[20]⏰ {} 루틴 「{}」 실행 완료 — 칠판에 승인 대기 1건이 있어요!\\n{}\\n\\q[✓ 허용,__agent_approve_once__]\\n\\q[✓ 항상 허용,__agent_approve_always__]\\n\\q[× 거절,__agent_reject__]\\n\\q[🖍 칠판 열기,__agent_open_board__]\\1\\s[14]칠판에 깔끔하게 정리해 두었어요!\\e",
                if is_auto { "예약" } else { "수동" },
                rtitle,
                sum
            ),
            UiLang::Ja => format!(
                "\\0\\s[20]⏰ {}ルーチン「{}」を実行しました — 黒板に承認待ちが1件あります！\\n{}\\n\\q[✓ 許可,__agent_approve_once__]\\n\\q[✓ 常に許可,__agent_approve_always__]\\n\\q[× 却下,__agent_reject__]\\n\\q[🖍 黒板を開く,__agent_open_board__]\\1\\s[14]黒板にまとめておいたよ！\\e",
                if is_auto { "予約" } else { "手動" },
                rtitle,
                sum
            ),
            UiLang::En => format!(
                "\\0\\s[20]⏰ {} routine '{}' ran — 1 approval waiting on Chalkboard!\\n{}\\n\\q[✓ Allow,__agent_approve_once__]\\n\\q[✓ Always Allow,__agent_approve_always__]\\n\\q[× Reject,__agent_reject__]\\n\\q[🖍 Open Chalkboard,__agent_open_board__]\\1\\s[14]All neatly written on the board!\\e",
                if is_auto { "Scheduled" } else { "Manual" },
                rtitle,
                sum
            ),
        }
    } else {
        let sum = snap
            .mission
            .summary_lines
            .first()
            .map(|s| esc(s))
            .unwrap_or_else(|| rtitle.clone());
        match lang {
            UiLang::Ko => format!(
                "\\0\\s[20]⏰ {} 루틴 「{}」 완료!\\n{}\\n\\q[🖍 칠판 보기,__agent_open_board__] \\q[⏰ 루틴 설정,__routine_hub__]\\1\\s[14]조용히 백그라운드에서 끝내두었어요!\\e",
                if is_auto { "예약" } else { "수동" },
                rtitle,
                sum
            ),
            UiLang::Ja => format!(
                "\\0\\s[20]⏰ {}ルーチン「{}」完了！\\n{}\\n\\q[🖍 黒板を見る,__agent_open_board__] \\q[⏰ ルーチン設定,__routine_hub__]\\1\\s[14]バックグラウンドでそっと片付けたよ！\\e",
                if is_auto { "予約" } else { "手動" },
                rtitle,
                sum
            ),
            UiLang::En => format!(
                "\\0\\s[20]⏰ {} routine '{}' complete!\\n{}\\n\\q[🖍 View Chalkboard,__agent_open_board__] \\q[⏰ Routines,__routine_hub__]\\1\\s[14]Finished quietly in the background!\\e",
                if is_auto { "Scheduled" } else { "Manual" },
                rtitle,
                sum
            ),
        }
    }
}

/// Interactive Engineer Mode balloon hub for viewing, toggling, and running scheduled routines.
pub fn build_routines_hub_script(store: &RoutineStoreData, lang: UiLang) -> String {
    let esc = morning_briefing::escape_sakura_plain;
    let master_badge = if store.enabled { "ON" } else { "OFF" };
    let mut lines = String::new();
    match lang {
        UiLang::Ko => {
            lines.push_str(&format!(
                "\\_q\\0\\s[20]⏰ AI 비서 예약 루틴 스케줄러 [자동 실행: {}]\\n",
                master_badge
            ));
            lines.push_str("방해금지·전체화면·포모도로 집중 중에는 자동 연기돼요.\\n");
        }
        UiLang::Ja => {
            lines.push_str(&format!(
                "\\_q\\0\\s[20]⏰ AI秘書 予約ルーチンスケジューラ [自動実行: {}]\\n",
                master_badge
            ));
            lines.push_str("おやすみ・全画面・集中中は自動で延期されます。\\n");
        }
        UiLang::En => {
            lines.push_str(&format!(
                "\\_q\\0\\s[20]⏰ AI Secretary Routine Scheduler [Auto: {}]\\n",
                master_badge
            ));
            lines.push_str("Auto-defers during Quiet Mode, Fullscreen & Pomodoro.\\n");
        }
    }

    for r in store.routines.iter().take(6) {
        let on_off = if r.enabled { "✓" } else { "·" };
        let title = esc(&r.display_title(lang));
        let cad = r.cadence.label(lang);
        let hhmm = r.time_hhmm();
        let run_lbl = match lang {
            UiLang::Ko => "▶실행",
            UiLang::Ja => "▶実行",
            UiLang::En => "▶Run",
        };
        lines.push_str(&format!(
            "\\q[{} {} {} {},__routine_toggle_{}__] \\q[{},__routine_run_{}__]\\n",
            on_off, hhmm, cad, title, r.id, run_lbl, r.id
        ));
    }

    let (master_btn, board_btn, kero_line) = match lang {
        UiLang::Ko => (
            if store.enabled {
                "⏸ 자동 스케줄 끄기"
            } else {
                "▶ 자동 스케줄 켜기"
            },
            "🖍 칠판 열기",
            "원하는 루틴만 켜두면 정해진 시각에 칠판으로 조용히 보고할게요!",
        ),
        UiLang::Ja => (
            if store.enabled {
                "⏸ 自動スケジュールOFF"
            } else {
                "▶ 自動スケジュールON"
            },
            "🖍 黒板を開く",
            "必要なルーチンだけONにすれば、定刻に黒板へ静かに報告するよ！",
        ),
        UiLang::En => (
            if store.enabled {
                "⏸ Disable Auto Scheduler"
            } else {
                "▶ Enable Auto Scheduler"
            },
            "🖍 Open Chalkboard",
            "Toggle the routines you want and we'll quietly report on the Chalkboard!",
        ),
    };
    lines.push_str(&format!(
        "\\q[{},__routine_master_toggle__]  \\q[{},__agent_open_board__]\\_q\\1\\s[14]{}\\e",
        master_btn, board_btn, kero_line
    ));
    lines
}

pub fn routine_store_json(store: &RoutineStoreData, lang: UiLang) -> Value {
    let active_count = store.routines.iter().filter(|r| r.enabled).count();
    json!({
        "enabled": store.enabled,
        "routine_count": store.routines.len(),
        "active_routine_count": active_count,
        "routines": store.routines.iter().map(|r| json!({
            "id": r.id,
            "title": r.display_title(lang),
            "preset": r.preset.id(),
            "cadence": r.cadence.id(),
            "cadence_label": r.cadence.label(lang),
            "hour": r.hour,
            "minute": r.minute,
            "time": r.time_hhmm(),
            "enabled": r.enabled,
            "builtin": r.builtin,
            "last_run_date": r.last_run_date,
            "last_run_status": r.last_run_status,
        })).collect::<Vec<_>>(),
        "recent_runs": store.recent_runs,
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
            "nanikaai_routines_{tag}_{}_{}",
            std::process::id(),
            ns
        ));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn default_opt_in_off_and_atomic_dirty_checked_persistence() {
        let dir = fresh_dir("persist");
        let mut store = load_routine_store(&dir);
        assert!(!store.enabled, "routines must be opt-in OFF by default");
        assert_eq!(store.routines.len(), 4);

        store.enabled = true;
        assert!(save_routine_store(&dir, &store).unwrap());
        // Identical save skips disk rewrite
        assert!(!save_routine_store(&dir, &store).unwrap());

        let reloaded = load_routine_store(&dir);
        assert!(reloaded.enabled);
        assert_eq!(reloaded.routines.len(), 4);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn evaluate_due_routine_handles_deferral_cadence_and_once_per_day() {
        let mut store = RoutineStoreData::default();
        // Disabled master => never due
        assert_eq!(
            evaluate_due_routine(&store, "2026-12-21", Weekday::Mon, 8, 30, false),
            RoutineTickDecision::None
        );

        store.enabled = true;
        // Suppressed (quiet/fullscreen/pomodoro) => Deferred
        assert_eq!(
            evaluate_due_routine(&store, "2026-12-21", Weekday::Mon, 8, 35, true),
            RoutineTickDecision::Deferred {
                routine_id: "morning_routine".to_string()
            }
        );
        // Idle within catch-up window => Due
        assert_eq!(
            evaluate_due_routine(&store, "2026-12-21", Weekday::Mon, 9, 10, false),
            RoutineTickDecision::Due {
                routine_id: "morning_routine".to_string()
            }
        );
        // Already ran today => skip morning, check midday on Sunday (weekday-only skipped!)
        store.routines[0].last_run_date = Some("2026-12-20".to_string());
        assert_eq!(
            evaluate_due_routine(&store, "2026-12-20", Weekday::Sun, 13, 35, false),
            RoutineTickDecision::None
        );
        // On Monday 13:35 => midday_notes_audit is due
        store.routines[0].last_run_date = Some("2026-12-21".to_string());
        assert_eq!(
            evaluate_due_routine(&store, "2026-12-21", Weekday::Mon, 13, 35, false),
            RoutineTickDecision::Due {
                routine_id: "midday_notes_audit".to_string()
            }
        );
    }

    #[test]
    fn execute_routine_runs_chalkboard_preset_and_logs_run() {
        let _guard = agent_secretary::acquire_test_lock();
        let dir = fresh_dir("exec");
        agent_secretary::set_agent_storage_dir(dir.clone());
        let (store, snap, script) = execute_routine_by_id(
            &dir,
            "midday_notes_audit",
            "scheduled",
            None,
            &[],
            UiLang::Ko,
            true,
        )
        .expect("execute read-only routine");
        assert_eq!(snap.mission.status, MissionStatus::Completed);
        assert_eq!(store.recent_runs.len(), 1);
        assert_eq!(store.recent_runs[0].routine_id, "midday_notes_audit");
        assert!(script.contains("\\s[20]"));
        assert!(script.contains("__agent_open_board__"));
        let _ = fs::remove_dir_all(&dir);
    }
}
