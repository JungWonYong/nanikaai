use crate::i18n::UiLang;
use chrono::{Datelike, Local, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const MIN_WELLNESS_INTERVAL_MIN: u32 = 10;
pub const MAX_WELLNESS_INTERVAL_MIN: u32 = 90;
pub const DEFAULT_WELLNESS_INTERVAL_MIN: u32 = 20;
pub const MAX_WELLNESS_DAYS_STORED: usize = 90;
pub const WELLNESS_BOND_XP_REWARD: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WellnessKind {
    EyeRest,
    Hydrate,
    Stretch,
}

impl WellnessKind {
    pub fn id(self) -> &'static str {
        match self {
            WellnessKind::EyeRest => "eye_rest",
            WellnessKind::Hydrate => "hydrate",
            WellnessKind::Stretch => "stretch",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "eye" | "eye_rest" | "20-20-20" | "eyes" | "눈" | "目" => Some(WellnessKind::EyeRest),
            "hydrate" | "water" | "drink" | "물" | "수분" | "水分" => Some(WellnessKind::Hydrate),
            "stretch" | "posture" | "break" | "스트레칭" | "ストレッチ" => Some(WellnessKind::Stretch),
            _ => None,
        }
    }

    pub fn next_in_cycle(self) -> Self {
        match self {
            WellnessKind::EyeRest => WellnessKind::Hydrate,
            WellnessKind::Hydrate => WellnessKind::Stretch,
            WellnessKind::Stretch => WellnessKind::EyeRest,
        }
    }

    pub fn from_turn(turn: u32) -> Self {
        match turn % 3 {
            0 => WellnessKind::EyeRest,
            1 => WellnessKind::Hydrate,
            _ => WellnessKind::Stretch,
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            WellnessKind::EyeRest => "👁",
            WellnessKind::Hydrate => "💧",
            WellnessKind::Stretch => "🧘",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DailyWellnessLog {
    pub eye_rests: u32,
    pub hydrations: u32,
    pub stretches: u32,
    pub snoozes: u32,
}

impl DailyWellnessLog {
    pub fn total_done(&self) -> u32 {
        self.eye_rests
            .saturating_add(self.hydrations)
            .saturating_add(self.stretches)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct WellnessStoreData {
    #[serde(default)]
    pub days: BTreeMap<String, DailyWellnessLog>,
    #[serde(default)]
    pub next_turn: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct WellnessSummary {
    pub enabled: bool,
    pub interval_min: u32,
    pub today_date: String,
    pub today_eye_rests: u32,
    pub today_hydrations: u32,
    pub today_stretches: u32,
    pub today_total: u32,
    pub today_snoozes: u32,
    pub total_completed_all_time: u32,
    pub streak_days: u32,
    pub next_kind: WellnessKind,
}

pub fn clamp_wellness_interval_min(minutes: u32) -> u32 {
    minutes.clamp(MIN_WELLNESS_INTERVAL_MIN, MAX_WELLNESS_INTERVAL_MIN)
}

pub fn wellness_store_path(config_dir: &Path) -> PathBuf {
    config_dir.join("wellness_stats.json")
}

pub fn today_iso_date() -> String {
    let now = Local::now();
    format!("{:04}-{:02}-{:02}", now.year(), now.month(), now.day())
}

pub fn load_wellness_store(config_dir: &Path) -> WellnessStoreData {
    let path = wellness_store_path(config_dir);
    let Ok(raw) = fs::read_to_string(path) else {
        return WellnessStoreData::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

/// Persists `wellness_stats.json` atomically, skipping disk I/O when serialized bytes are unchanged.
pub fn save_wellness_store(config_dir: &Path, data: &WellnessStoreData) -> Result<(), String> {
    let mut trimmed = data.clone();
    while trimmed.days.len() > MAX_WELLNESS_DAYS_STORED {
        if let Some(oldest) = trimmed.days.keys().next().cloned() {
            trimmed.days.remove(&oldest);
        } else {
            break;
        }
    }
    let bytes = serde_json::to_vec_pretty(&trimmed).map_err(|e| e.to_string())?;
    let path = wellness_store_path(config_dir);
    if let Ok(existing) = fs::read(&path) {
        if existing == bytes {
            return Ok(());
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

/// Computes consecutive wellness streak days (with yesterday grace if user hasn't completed one today yet).
pub fn compute_wellness_streak(days: &BTreeMap<String, DailyWellnessLog>, today_str: &str) -> u32 {
    let Ok(today) = NaiveDate::parse_from_str(today_str, "%Y-%m-%d") else {
        return 0;
    };
    let mut cursor = today;
    let today_done = days.get(today_str).map_or(0, DailyWellnessLog::total_done);
    if today_done == 0 {
        let Some(prev) = cursor.pred_opt() else {
            return 0;
        };
        cursor = prev;
    }
    let mut streak = 0u32;
    loop {
        let key = format!("{:04}-{:02}-{:02}", cursor.year(), cursor.month(), cursor.day());
        if days.get(&key).map_or(0, DailyWellnessLog::total_done) > 0 {
            streak = streak.saturating_add(1);
            let Some(prev) = cursor.pred_opt() else {
                break;
            };
            cursor = prev;
        } else {
            break;
        }
    }
    streak
}

pub fn summarize_wellness(
    data: &WellnessStoreData,
    enabled: bool,
    interval_min: u32,
    today_str: &str,
) -> WellnessSummary {
    let today_log = data.days.get(today_str).cloned().unwrap_or_default();
    let total_all: u32 = data.days.values().map(DailyWellnessLog::total_done).sum();
    let streak = compute_wellness_streak(&data.days, today_str);
    WellnessSummary {
        enabled,
        interval_min: clamp_wellness_interval_min(interval_min),
        today_date: today_str.to_string(),
        today_eye_rests: today_log.eye_rests,
        today_hydrations: today_log.hydrations,
        today_stretches: today_log.stretches,
        today_total: today_log.total_done(),
        today_snoozes: today_log.snoozes,
        total_completed_all_time: total_all,
        streak_days: streak,
        next_kind: WellnessKind::from_turn(data.next_turn),
    }
}

pub fn get_wellness_summary(config_dir: &Path, enabled: bool, interval_min: u32) -> WellnessSummary {
    let data = load_wellness_store(config_dir);
    let today = today_iso_date();
    summarize_wellness(&data, enabled, interval_min, &today)
}

pub fn record_wellness_completion(
    config_dir: &Path,
    kind: WellnessKind,
    enabled: bool,
    interval_min: u32,
    persist: bool,
) -> WellnessSummary {
    let mut data = load_wellness_store(config_dir);
    let today = today_iso_date();
    let entry = data.days.entry(today.clone()).or_default();
    match kind {
        WellnessKind::EyeRest => entry.eye_rests = entry.eye_rests.saturating_add(1),
        WellnessKind::Hydrate => entry.hydrations = entry.hydrations.saturating_add(1),
        WellnessKind::Stretch => entry.stretches = entry.stretches.saturating_add(1),
    }
    data.next_turn = data.next_turn.wrapping_add(1);
    if persist {
        let _ = save_wellness_store(config_dir, &data);
    }
    summarize_wellness(&data, enabled, interval_min, &today)
}

pub fn record_wellness_snooze(
    config_dir: &Path,
    enabled: bool,
    interval_min: u32,
    persist: bool,
) -> WellnessSummary {
    let mut data = load_wellness_store(config_dir);
    let today = today_iso_date();
    let entry = data.days.entry(today.clone()).or_default();
    entry.snoozes = entry.snoozes.saturating_add(1);
    if persist {
        let _ = save_wellness_store(config_dir, &data);
    }
    summarize_wellness(&data, enabled, interval_min, &today)
}

pub fn reset_today_wellness(
    config_dir: &Path,
    enabled: bool,
    interval_min: u32,
    persist: bool,
) -> WellnessSummary {
    let mut data = load_wellness_store(config_dir);
    let today = today_iso_date();
    data.days.remove(&today);
    if persist {
        let _ = save_wellness_store(config_dir, &data);
    }
    summarize_wellness(&data, enabled, interval_min, &today)
}

/// Decides whether an automatic wellness nudge should trigger now.
/// Strictly suppresses nudges during Quiet Mode, fullscreen, active Pomodoro focus,
/// active narration, open chat input, or hidden characters.
#[allow(clippy::too_many_arguments)]
pub fn should_fire_wellness_nudge(
    enabled: bool,
    quiet_mode: bool,
    all_fullscreen: bool,
    pomodoro_focus_active: bool,
    narration_active: bool,
    communicate_open: bool,
    characters_hidden: bool,
    elapsed_secs: u64,
    interval_min: u32,
) -> bool {
    if !enabled
        || quiet_mode
        || all_fullscreen
        || pomodoro_focus_active
        || narration_active
        || communicate_open
        || characters_hidden
    {
        return false;
    }
    let threshold = (clamp_wellness_interval_min(interval_min) as u64) * 60;
    elapsed_secs >= threshold
}

/// Builds a gentle interactive Sakura Script wellness nudge card (`\_q` instant).
pub fn build_wellness_nudge_script(
    summary: &WellnessSummary,
    kind: WellnessKind,
    lang: UiLang,
) -> String {
    let state_tag = match (summary.enabled, lang) {
        (true, UiLang::Ja) => format!("ON ({}分)", summary.interval_min),
        (false, UiLang::Ja) => format!("OFF ({}分)", summary.interval_min),
        (true, UiLang::Ko) => format!("ON ({}분)", summary.interval_min),
        (false, UiLang::Ko) => format!("OFF ({}분)", summary.interval_min),
        (true, UiLang::En) => format!("ON ({}m)", summary.interval_min),
        (false, UiLang::En) => format!("OFF ({}m)", summary.interval_min),
    };
    let (title, tip, done_lbl, snooze_lbl, toggle_lbl, next_lbl) = match (kind, lang) {
        (WellnessKind::EyeRest, UiLang::Ja) => (
            "👁 20-20-20 目のリフレッシュタイム！",
            "20秒だけ画面から目を離して、遠くを見ながらゆっくり瞬きしよう。",
            "✓ 休憩できた (+5 XP)",
            "⏰ 5分後に再通知",
            if summary.enabled { "🌙 通知をOFF" } else { "🌿 通知をON" },
            "🔄 次のケア",
        ),
        (WellnessKind::Hydrate, UiLang::Ja) => (
            "💧 ひとくち水分補給タイム！",
            "集中が続くときこそお水やお茶を一口。喉と頭をリフレッシュしよう。",
            "✓ 水分補給した (+5 XP)",
            "⏰ 5分後に再通知",
            if summary.enabled { "🌙 通知をOFF" } else { "🌿 通知をON" },
            "🔄 次のケア",
        ),
        (WellnessKind::Stretch, UiLang::Ja) => (
            "🧘 20秒 肩・首ゆるストレッチ！",
            "肩をぐっと上げてストンと下ろし、首を左右にゆっくり伸ばそう。",
            "✓ ストレッチ完了 (+5 XP)",
            "⏰ 5分後に再通知",
            if summary.enabled { "🌙 通知をOFF" } else { "🌿 通知をON" },
            "🔄 次のケア",
        ),
        (WellnessKind::EyeRest, UiLang::Ko) => (
            "👁 20-20-20 눈 휴식 타임!",
            "20초만 화면에서 눈을 떼고 6m 먼 곳을 보며 천천히 눈을 깜빡여 보세요.",
            "✓ 눈 휴식 완료 (+5 XP)",
            "⏰ 5분 뒤 다시 알림",
            if summary.enabled { "🌙 알림 끄기" } else { "🌿 알림 켜기" },
            "🔄 다음 케어",
        ),
        (WellnessKind::Hydrate, UiLang::Ko) => (
            "💧 수분 보충 타임!",
            "집중하다 보면 물을 잊기 쉬워요. 시원한 물 한 모금으로 머리를 맑게 해 보세요.",
            "✓ 물 마시기 완료 (+5 XP)",
            "⏰ 5분 뒤 다시 알림",
            if summary.enabled { "🌙 알림 끄기" } else { "🌿 알림 켜기" },
            "🔄 다음 케어",
        ),
        (WellnessKind::Stretch, UiLang::Ko) => (
            "🧘 20초 어깨·목 스트레칭!",
            "어깨를 으쓱 올렸다가 툭 내리고 목을 좌우로 부드럽게 풀어 보세요.",
            "✓ 스트레칭 완료 (+5 XP)",
            "⏰ 5분 뒤 다시 알림",
            if summary.enabled { "🌙 알림 끄기" } else { "🌿 알림 켜기" },
            "🔄 다음 케어",
        ),
        (WellnessKind::EyeRest, UiLang::En) => (
            "👁 20-20-20 Eye-Rest Micro-Break!",
            "Look 20 feet away for 20 seconds and blink gently to relax eye strain.",
            "✓ Done (+5 XP)",
            "⏰ Snooze 5m",
            if summary.enabled { "🌙 Turn OFF" } else { "🌿 Turn ON" },
            "🔄 Next Tip",
        ),
        (WellnessKind::Hydrate, UiLang::En) => (
            "💧 Quick Hydration Check!",
            "Take a refreshing sip of water or tea to keep your focus sharp.",
            "✓ Hydrated (+5 XP)",
            "⏰ Snooze 5m",
            if summary.enabled { "🌙 Turn OFF" } else { "🌿 Turn ON" },
            "🔄 Next Tip",
        ),
        (WellnessKind::Stretch, UiLang::En) => (
            "🧘 20-Second Shoulder & Neck Stretch!",
            "Roll your shoulders back, drop tension, and gently tilt your neck side to side.",
            "✓ Stretched (+5 XP)",
            "⏰ Snooze 5m",
            if summary.enabled { "🌙 Turn OFF" } else { "🌿 Turn ON" },
            "🔄 Next Tip",
        ),
    };
    let stats_line = match lang {
        UiLang::Ja => format!(
            "📊 今日: 👁{} · 💧{} · 🧘{}（計{}回 · 連続{}日） · 自動通知: {}",
            summary.today_eye_rests,
            summary.today_hydrations,
            summary.today_stretches,
            summary.today_total,
            summary.streak_days,
            state_tag
        ),
        UiLang::Ko => format!(
            "📊 오늘: 👁{} · 💧{} · 🧘{} (총 {}회 · 연속 {}일) · 자동알림: {}",
            summary.today_eye_rests,
            summary.today_hydrations,
            summary.today_stretches,
            summary.today_total,
            summary.streak_days,
            state_tag
        ),
        UiLang::En => format!(
            "📊 Today: 👁{} · 💧{} · 🧘{} (Total {} · {}d streak) · Auto: {}",
            summary.today_eye_rests,
            summary.today_hydrations,
            summary.today_stretches,
            summary.today_total,
            summary.streak_days,
            state_tag
        ),
    };
    let done_id = format!("__wellness_done_{}__", kind.id());
    format!(
        "\\_q\\0\\s[5]{title}\\n{tip}\\n{stats_line}\\n\
         \\q[{done_lbl},{done_id}]  \\q[{snooze_lbl},__wellness_snooze_5__]\\n\
         \\q[{toggle_lbl},__wellness_toggle__]  \\q[{next_lbl},__wellness_next__]\\_q\\e"
    )
}

pub fn build_wellness_done_script(
    summary: &WellnessSummary,
    kind: WellnessKind,
    bond_xp_gain: u32,
    lang: UiLang,
) -> String {
    let icon = kind.icon();
    match lang {
        UiLang::Ja => format!(
            "\\_q\\0\\s[5]{icon} おつかれさま！リフレッシュ完了だね！(＋{bond_xp_gain} 絆XP · 今日{}回 / 連続{}日)\\n\\q[🌿 ウェルネス状態を見る,__wellness_show__]\\_q\\e",
            summary.today_total, summary.streak_days
        ),
        UiLang::Ko => format!(
            "\\_q\\0\\s[5]{icon} 잘했어요! 상쾌하게 리프레시 완료! (+{bond_xp_gain} 유대 XP · 오늘 {}회 / 연속 {}일)\\n\\q[🌿 웰니스 카드 보기,__wellness_show__]\\_q\\e",
            summary.today_total, summary.streak_days
        ),
        UiLang::En => format!(
            "\\_q\\0\\s[5]{icon} Nice work! Micro-break logged (+{bond_xp_gain} Bond XP · {} today / {}d streak).\\n\\q[🌿 View Wellness Card,__wellness_show__]\\_q\\e",
            summary.today_total, summary.streak_days
        ),
    }
}

pub fn wellness_summary_json(summary: &WellnessSummary) -> Value {
    json!({
        "enabled": summary.enabled,
        "interval_min": summary.interval_min,
        "today_date": summary.today_date,
        "today_eye_rests": summary.today_eye_rests,
        "today_hydrations": summary.today_hydrations,
        "today_stretches": summary.today_stretches,
        "today_total": summary.today_total,
        "today_snoozes": summary.today_snoozes,
        "total_completed_all_time": summary.total_completed_all_time,
        "streak_days": summary.streak_days,
        "next_kind": summary.next_kind.id(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suppression_guard_blocks_all_busy_states() {
        assert!(should_fire_wellness_nudge(true, false, false, false, false, false, false, 1200, 20));
        assert!(!should_fire_wellness_nudge(false, false, false, false, false, false, false, 1200, 20));
        assert!(!should_fire_wellness_nudge(true, true, false, false, false, false, false, 1200, 20));
        assert!(!should_fire_wellness_nudge(true, false, true, false, false, false, false, 1200, 20));
        assert!(!should_fire_wellness_nudge(true, false, false, true, false, false, false, 1200, 20));
        assert!(!should_fire_wellness_nudge(true, false, false, false, true, false, false, 1200, 20));
        assert!(!should_fire_wellness_nudge(true, false, false, false, false, true, false, 1200, 20));
        assert!(!should_fire_wellness_nudge(true, false, false, false, false, false, true, 1200, 20));
        assert!(!should_fire_wellness_nudge(true, false, false, false, false, false, false, 600, 20));
    }

    #[test]
    fn wellness_completion_streak_and_atomic_persistence() {
        let tmp = std::env::temp_dir().join(format!("nanikaai_wellness_unit_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let s1 = record_wellness_completion(&tmp, WellnessKind::EyeRest, true, 20, true);
        assert_eq!(s1.today_eye_rests, 1);
        assert_eq!(s1.today_total, 1);
        assert_eq!(s1.streak_days, 1);
        assert_eq!(s1.next_kind, WellnessKind::Hydrate);

        let s2 = record_wellness_snooze(&tmp, true, 20, true);
        assert_eq!(s2.today_snoozes, 1);

        let reloaded = get_wellness_summary(&tmp, true, 20);
        assert_eq!(reloaded.today_eye_rests, 1);
        assert_eq!(reloaded.today_snoozes, 1);

        let script = build_wellness_nudge_script(&reloaded, WellnessKind::EyeRest, UiLang::Ko);
        assert!(script.contains("__wellness_done_eye_rest__"));
        assert!(script.contains("__wellness_snooze_5__"));

        let _ = fs::remove_dir_all(&tmp);
    }
}
