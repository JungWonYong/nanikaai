//! Ambient Morning Briefing (`SPEC-ACC-11`):
//! Offline deterministic synthesis of today's calendar schedule, open quick memos,
//! open-book task diary items, and Pomodoro focus streak into a mascot dialogue,
//! GFM Markdown export, HTTP API payload, MCP tool/resource, and safe read-only AI tool.

use crate::accessory_utils::{sanitize_clipboard_for_ai, MemoItem, MemoStore};
use crate::calendar_sync::{CalendarEvent, CalendarSyncState};
use crate::focus_stats::{
    current_focus_summary, load_focus_stats_from_path, summarize_at, FocusSummary,
};
use crate::i18n::UiLang;
use crate::task_diary::{current_diary, DiaryTaskStatus, TaskDiary};
use chrono::{DateTime, Datelike, Local, TimeZone, Timelike, Weekday};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;

/// Earliest allowed automatic morning briefing trigger hour (local time).
pub const MIN_BRIEFING_HOUR: u8 = 5;
/// Latest allowed automatic morning briefing trigger hour (local time).
pub const MAX_BRIEFING_HOUR: u8 = 12;
/// Default automatic morning briefing trigger hour (09:00 local time).
pub const DEFAULT_BRIEFING_HOUR: u8 = 9;
/// Automatic briefing cutoff hour (do not auto-fire a morning briefing late in the day).
pub const AUTO_BRIEFING_CUTOFF_HOUR: u32 = 15;
/// Maximum number of calendar events listed in a briefing summary.
pub const MAX_BRIEFING_EVENTS: usize = 5;
/// Maximum number of open quick memos listed in a briefing summary.
pub const MAX_BRIEFING_MEMOS: usize = 5;
/// Maximum number of open task diary items listed in a briefing summary.
pub const MAX_BRIEFING_DIARY_TASKS: usize = 5;

/// Clamps the automatic morning briefing hour into `5..=12`.
pub fn clamp_briefing_hour(hour: u8) -> u8 {
    hour.clamp(MIN_BRIEFING_HOUR, MAX_BRIEFING_HOUR)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BriefingEventItem {
    pub time_label: String,
    pub summary: String,
    pub location: String,
    pub all_day: bool,
    pub requires_travel: bool,
    pub travel_mins: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BriefingMemoItem {
    pub id: u64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BriefingDiaryItem {
    pub index: usize,
    pub title: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BriefingFocusSnapshot {
    pub today_sessions: u32,
    pub today_focus_mins: u32,
    pub current_streak_days: u32,
    pub best_streak_days: u32,
    pub week_focus_mins: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MorningBriefing {
    pub date: String,
    pub weekday: String,
    pub greeting: String,
    pub today_events_total: usize,
    pub today_events: Vec<BriefingEventItem>,
    pub open_memos_total: usize,
    pub open_memos: Vec<BriefingMemoItem>,
    pub diary_title: String,
    pub diary_open_count: usize,
    pub diary_done_count: usize,
    pub diary_total_count: usize,
    pub diary_open_tasks: Vec<BriefingDiaryItem>,
    pub focus: BriefingFocusSnapshot,
    pub readiness_tip: String,
    pub sakura_script: String,
    pub markdown: String,
}

/// Sanitizes untrusted user/calendar/memo text before placing into a briefing payload.
/// Secret-looking strings (API keys, private keys, bearer tokens, etc.) are redacted.
pub fn sanitize_briefing_text(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if sanitize_clipboard_for_ai(trimmed).is_err() {
        return "[redacted]".to_string();
    }
    let cleaned: String = trimmed
        .chars()
        .map(|c| {
            if c == '\r' || c == '\n' || c == '\t' {
                ' '
            } else {
                c
            }
        })
        .filter(|c| !c.is_control())
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for (idx, ch) in collapsed.chars().enumerate() {
        if idx >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

/// Escapes Sakura Script metacharacters from plain briefing text so external data
/// (calendar titles, memos, diary rows) can never inject Sakura tags.
pub fn escape_sakura_plain(raw: &str) -> String {
    raw.replace('\\', "＼")
        .replace('[', "［")
        .replace(']', "］")
}

fn localized_weekday(wd: Weekday, lang: UiLang) -> &'static str {
    match lang {
        UiLang::Ja => match wd {
            Weekday::Mon => "月",
            Weekday::Tue => "火",
            Weekday::Wed => "水",
            Weekday::Thu => "木",
            Weekday::Fri => "金",
            Weekday::Sat => "土",
            Weekday::Sun => "日",
        },
        UiLang::Ko => match wd {
            Weekday::Mon => "월",
            Weekday::Tue => "화",
            Weekday::Wed => "수",
            Weekday::Thu => "목",
            Weekday::Fri => "금",
            Weekday::Sat => "토",
            Weekday::Sun => "일",
        },
        UiLang::En => match wd {
            Weekday::Mon => "Mon",
            Weekday::Tue => "Tue",
            Weekday::Wed => "Wed",
            Weekday::Thu => "Thu",
            Weekday::Fri => "Fri",
            Weekday::Sat => "Sat",
            Weekday::Sun => "Sun",
        },
    }
}

fn localized_greeting(hour: u32, lang: UiLang) -> &'static str {
    match lang {
        UiLang::Ja => {
            if hour < 11 {
                "おはようございます！今日のブリーフィングをお届けします。"
            } else if hour < 17 {
                "こんにちは！本日の予定と作業状況のまとめです。"
            } else {
                "お疲れさまです！今日の残り予定と進捗サマリーです。"
            }
        }
        UiLang::Ko => {
            if hour < 11 {
                "좋은 아침이에요! 오늘의 브리핑을 정리해 드릴게요."
            } else if hour < 17 {
                "안녕하세요! 오늘 일정과 작업 현황 요약이에요."
            } else {
                "수고 많으셨어요! 오늘 남은 일정과 진행 요약이에요."
            }
        }
        UiLang::En => {
            if hour < 11 {
                "Good morning! Here is your unified briefing for today."
            } else if hour < 17 {
                "Hello! Here is your daily schedule and focus briefing."
            } else {
                "Good evening! Here is your remaining schedule and progress summary."
            }
        }
    }
}

fn event_occurs_on_local_date(ev: &CalendarEvent, today: chrono::NaiveDate) -> bool {
    let Some(start_dt) = Local.timestamp_opt(ev.start_ts, 0).single() else {
        return false;
    };
    let start_date = start_dt.date_naive();
    if start_date == today {
        return true;
    }
    if ev.end_ts > ev.start_ts {
        if let Some(end_dt) = Local.timestamp_opt(ev.end_ts, 0).single() {
            let end_date = if ev.all_day && end_dt.hour() == 0 && end_dt.minute() == 0 {
                end_dt.date_naive().pred_opt().unwrap_or(end_dt.date_naive())
            } else {
                end_dt.date_naive()
            };
            return start_date <= today && today <= end_date;
        }
    }
    false
}

fn format_event_time_label(ev: &CalendarEvent, lang: UiLang) -> String {
    if ev.all_day {
        return match lang {
            UiLang::Ja => "終日".to_string(),
            UiLang::Ko => "종일".to_string(),
            UiLang::En => "All day".to_string(),
        };
    }
    Local
        .timestamp_opt(ev.start_ts, 0)
        .single()
        .map(|dt| dt.format("%H:%M").to_string())
        .unwrap_or_else(|| "--:--".to_string())
}

fn build_readiness_tip(
    events: &[BriefingEventItem],
    events_total: usize,
    open_memos_total: usize,
    open_memos: &[BriefingMemoItem],
    diary_open_count: usize,
    diary_open_tasks: &[BriefingDiaryItem],
    focus: &BriefingFocusSnapshot,
    lang: UiLang,
) -> String {
    if let Some(travel_ev) = events.iter().find(|e| e.requires_travel) {
        return match lang {
            UiLang::Ja => format!(
                "移動あり予定「{}」({}・移動約{}分)の出発準備を早めに確認しましょう。",
                travel_ev.summary, travel_ev.time_label, travel_ev.travel_mins
            ),
            UiLang::Ko => format!(
                "이동 일정 '{}' ({}, 이동 약 {}분) 출발 준비를 미리 확인해 두세요.",
                travel_ev.summary, travel_ev.time_label, travel_ev.travel_mins
            ),
            UiLang::En => format!(
                "Prep ahead for travel event '{}' ({}, ~{}m transit).",
                travel_ev.summary, travel_ev.time_label, travel_ev.travel_mins
            ),
        };
    }
    if events_total >= 3 {
        return match lang {
            UiLang::Ja => format!(
                "本日は予定が{}件と多めです。合間に25分ポモドーロ集中枠を確保するのがおすすめです。",
                events_total
            ),
            UiLang::Ko => format!(
                "오늘 일정이 {}건으로 바쁜 편이에요. 일정 사이에 25분 포모도로 집중 블록을 확보해 보세요.",
                events_total
            ),
            UiLang::En => format!(
                "Busy day with {} events—protect a 25-min Pomodoro focus block between meetings.",
                events_total
            ),
        };
    }
    if focus.current_streak_days > 0 && focus.today_sessions == 0 {
        return match lang {
            UiLang::Ja => format!(
                "現在{}日連続フォーカス中！今日も1セット進めて記録を伸ばしましょう。",
                focus.current_streak_days
            ),
            UiLang::Ko => format!(
                "현재 {}일 연속 집중 스트릭 중! 오늘도 1세트 시작해서 기록을 이어가 보세요.",
                focus.current_streak_days
            ),
            UiLang::En => format!(
                "You're on a {}-day focus streak! Start 1 Pomodoro today to keep it alive.",
                focus.current_streak_days
            ),
        };
    }
    if let Some(first_task) = diary_open_tasks.first() {
        return match lang {
            UiLang::Ja => format!(
                "まずは未完了タスク「{}」（残り{}件）から25分集中で片付けましょう。",
                first_task.title, diary_open_count
            ),
            UiLang::Ko => format!(
                "미완료 태스크 '{}' (남은 {}건)부터 25분 집중으로 시작해 볼까요?",
                first_task.title, diary_open_count
            ),
            UiLang::En => format!(
                "Kick off with open diary task '{}' ({} remaining) in a 25-min focus block.",
                first_task.title, diary_open_count
            ),
        };
    }
    if let Some(first_memo) = open_memos.first() {
        return match lang {
            UiLang::Ja => format!(
                "未完了メモが{}件あります。「{}」から片付けるとスッキリしますよ。",
                open_memos_total, first_memo.text
            ),
            UiLang::Ko => format!(
                "미완료 퀵 메모가 {}건 있어요. '{}'부터 가볍게 정리해 보세요.",
                open_memos_total, first_memo.text
            ),
            UiLang::En => format!(
                "You have {} open memos—clear '{}' first for quick momentum.",
                open_memos_total, first_memo.text
            ),
        };
    }
    match lang {
        UiLang::Ja => "大きな詰まりはありません。今日の優先テーマを1つ決めて軽やかに始めましょう！".to_string(),
        UiLang::Ko => "급한 막힘 없이 여유로운 하루예요. 오늘의 핵심 목표 1가지를 정해 가볍게 시작해 보세요!".to_string(),
        UiLang::En => "Your slate is clear—pick one top priority and ease into deep work!".to_string(),
    }
}

fn build_markdown(
    date: &str,
    weekday: &str,
    greeting: &str,
    today_events_total: usize,
    today_events: &[BriefingEventItem],
    open_memos_total: usize,
    open_memos: &[BriefingMemoItem],
    diary_title: &str,
    diary_done_count: usize,
    diary_total_count: usize,
    diary_open_tasks: &[BriefingDiaryItem],
    focus: &BriefingFocusSnapshot,
    readiness_tip: &str,
    lang: UiLang,
) -> String {
    let (h_title, h_cal, h_memo, h_diary, h_focus, h_tip, none_lbl) = match lang {
        UiLang::Ja => (
            format!("# ☀️ デイリーブリーフィング ({date}・{weekday})"),
            "## 📅 今日の予定",
            "## 📝 未完了メモ",
            "## 📓 タスクダイアリー",
            "## 🍅 集中ストリーク",
            "## 💡 おすすめアクション",
            "なし",
        ),
        UiLang::Ko => (
            format!("# ☀️ 데일리 브리핑 ({date}・{weekday})"),
            "## 📅 오늘 일정",
            "## 📝 미완료 퀵 메모",
            "## 📓 태스크 다이어리",
            "## 🍅 집중 스트릭",
            "## 💡 오늘의 제안",
            "없음",
        ),
        UiLang::En => (
            format!("# ☀️ Daily Briefing ({date}, {weekday})"),
            "## 📅 Today's Schedule",
            "## 📝 Open Quick Memos",
            "## 📓 Task Diary",
            "## 🍅 Focus Streak",
            "## 💡 Readiness Tip",
            "None",
        ),
    };

    let mut md = String::with_capacity(512);
    md.push_str(&h_title);
    md.push_str("\n\n");
    md.push_str(greeting);
    md.push_str("\n\n");

    md.push_str(h_cal);
    md.push_str(&format!(" ({today_events_total})\n"));
    if today_events.is_empty() {
        md.push_str(&format!("- {none_lbl}\n"));
    } else {
        for ev in today_events {
            if ev.location.is_empty() {
                md.push_str(&format!("- `{}` {}\n", ev.time_label, ev.summary));
            } else {
                md.push_str(&format!(
                    "- `{}` {} ({})\n",
                    ev.time_label, ev.summary, ev.location
                ));
            }
        }
    }
    md.push('\n');

    md.push_str(h_memo);
    md.push_str(&format!(" ({open_memos_total})\n"));
    if open_memos.is_empty() {
        md.push_str(&format!("- {none_lbl}\n"));
    } else {
        for m in open_memos {
            md.push_str(&format!("- [ ] #{}: {}\n", m.id, m.text));
        }
    }
    md.push('\n');

    md.push_str(h_diary);
    if diary_total_count == 0 {
        md.push_str(&format!("\n- {none_lbl}\n"));
    } else {
        md.push_str(&format!(
            " — {} ({}/{})\n",
            diary_title, diary_done_count, diary_total_count
        ));
        if diary_open_tasks.is_empty() {
            let done_msg = match lang {
                UiLang::Ja => "全タスク完了済み！",
                UiLang::Ko => "모든 태스크 완료!",
                UiLang::En => "All tasks completed!",
            };
            md.push_str(&format!("- {done_msg}\n"));
        } else {
            for t in diary_open_tasks {
                md.push_str(&format!("- [ ] {}. {} ({})\n", t.index, t.title, t.status));
            }
        }
    }
    md.push('\n');

    md.push_str(h_focus);
    md.push('\n');
    let focus_line = match lang {
        UiLang::Ja => format!(
            "- 今日: {}回 ({}分) / 連続: {}日 (最長 {}日) / 7日間累計: {}分\n",
            focus.today_sessions,
            focus.today_focus_mins,
            focus.current_streak_days,
            focus.best_streak_days,
            focus.week_focus_mins
        ),
        UiLang::Ko => format!(
            "- 오늘: {}회 ({}분) / 연속: {}일 (최고 {}일) / 최근 7일: {}분\n",
            focus.today_sessions,
            focus.today_focus_mins,
            focus.current_streak_days,
            focus.best_streak_days,
            focus.week_focus_mins
        ),
        UiLang::En => format!(
            "- Today: {} sessions ({}m) / Streak: {}d (Best {}d) / 7-day total: {}m\n",
            focus.today_sessions,
            focus.today_focus_mins,
            focus.current_streak_days,
            focus.best_streak_days,
            focus.week_focus_mins
        ),
    };
    md.push_str(&focus_line);
    md.push('\n');

    md.push_str(h_tip);
    md.push_str("\n- ");
    md.push_str(readiness_tip);
    md.push('\n');

    md
}

fn build_sakura_script(
    date: &str,
    weekday: &str,
    greeting: &str,
    today_events_total: usize,
    today_events: &[BriefingEventItem],
    open_memos_total: usize,
    open_memos: &[BriefingMemoItem],
    diary_open_count: usize,
    diary_done_count: usize,
    diary_total_count: usize,
    focus: &BriefingFocusSnapshot,
    readiness_tip: &str,
    lang: UiLang,
) -> String {
    let mut s = String::with_capacity(512);
    s.push_str("\\0\\s[5]\\_q");
    let hdr = match lang {
        UiLang::Ja => format!("☀️ 今日のブリーフィング ({date}・{weekday})"),
        UiLang::Ko => format!("☀️ 오늘의 브리핑 ({date}・{weekday})"),
        UiLang::En => format!("☀️ Daily Briefing ({date}, {weekday})"),
    };
    s.push_str(&escape_sakura_plain(&hdr));
    s.push_str("\\n");
    s.push_str(&escape_sakura_plain(greeting));

    // Calendar section
    let cal_line = if today_events.is_empty() {
        match lang {
            UiLang::Ja => "📅 予定: なし".to_string(),
            UiLang::Ko => "📅 일정: 없음".to_string(),
            UiLang::En => "📅 Schedule: None".to_string(),
        }
    } else {
        let preview: Vec<String> = today_events
            .iter()
            .take(3)
            .map(|e| format!("{} {}", e.time_label, e.summary))
            .collect();
        let more = today_events_total.saturating_sub(preview.len());
        let tail = if more > 0 {
            match lang {
                UiLang::Ja => format!(" ほか{more}件"),
                UiLang::Ko => format!(" 외 {more}건"),
                UiLang::En => format!(" +{more} more"),
            }
        } else {
            String::new()
        };
        match lang {
            UiLang::Ja => format!("📅 予定({today_events_total}): {}{tail}", preview.join(" / ")),
            UiLang::Ko => format!("📅 일정({today_events_total}): {}{tail}", preview.join(" / ")),
            UiLang::En => format!("📅 Schedule({today_events_total}): {}{tail}", preview.join(" / ")),
        }
    };
    s.push_str("\\n");
    s.push_str(&escape_sakura_plain(&cal_line));

    // Memos + Diary summary line
    let memo_diary_line = match lang {
        UiLang::Ja => {
            let m_part = if let Some(first) = open_memos.first() {
                format!("📝 メモ{}件 (例: {})", open_memos_total, first.text)
            } else {
                "📝 メモ0件".to_string()
            };
            let d_part = if diary_total_count > 0 {
                format!(" / 📓 ダイアリー {diary_done_count}/{diary_total_count} (残{diary_open_count})")
            } else {
                String::new()
            };
            format!("{m_part}{d_part}")
        }
        UiLang::Ko => {
            let m_part = if let Some(first) = open_memos.first() {
                format!("📝 메모 {}건 (예: {})", open_memos_total, first.text)
            } else {
                "📝 메모 0건".to_string()
            };
            let d_part = if diary_total_count > 0 {
                format!(" / 📓 다이어리 {diary_done_count}/{diary_total_count} (남음 {diary_open_count})")
            } else {
                String::new()
            };
            format!("{m_part}{d_part}")
        }
        UiLang::En => {
            let m_part = if let Some(first) = open_memos.first() {
                format!("📝 {} open memos (e.g. {})", open_memos_total, first.text)
            } else {
                "📝 0 open memos".to_string()
            };
            let d_part = if diary_total_count > 0 {
                format!(" / 📓 Diary {diary_done_count}/{diary_total_count} ({diary_open_count} left)")
            } else {
                String::new()
            };
            format!("{m_part}{d_part}")
        }
    };
    s.push_str("\\n");
    s.push_str(&escape_sakura_plain(&memo_diary_line));

    // Focus streak line
    let focus_line = match lang {
        UiLang::Ja => format!(
            "🍅 集中: 今日{}回({}分) · 連続{}日 (最長{}日)",
            focus.today_sessions,
            focus.today_focus_mins,
            focus.current_streak_days,
            focus.best_streak_days
        ),
        UiLang::Ko => format!(
            "🍅 집중: 오늘 {}회({}분) · 연속 {}일 (최고 {}일)",
            focus.today_sessions,
            focus.today_focus_mins,
            focus.current_streak_days,
            focus.best_streak_days
        ),
        UiLang::En => format!(
            "🍅 Focus: {} today ({}m) · Streak {}d (Best {}d)",
            focus.today_sessions,
            focus.today_focus_mins,
            focus.current_streak_days,
            focus.best_streak_days
        ),
    };
    s.push_str("\\n");
    s.push_str(&escape_sakura_plain(&focus_line));

    // Quick action choices
    let (lbl_pomo, lbl_diary, lbl_memos, lbl_copy) = match lang {
        UiLang::Ja => (
            "🍅 25分集中開始",
            "📓 ダイアリー",
            "📝 付箋メモ",
            "📋 Markdownコピー",
        ),
        UiLang::Ko => (
            "🍅 25분 집중 시작",
            "📓 다이어리",
            "📝 퀵 메모",
            "📋 마크다운 복사",
        ),
        UiLang::En => (
            "🍅 Start 25m Focus",
            "📓 Task Diary",
            "📝 Quick Memos",
            "📋 Copy Markdown",
        ),
    };
    s.push_str(&format!(
        "\\n\\q[{lbl_pomo},__pomo_start__] \\q[{lbl_diary},__open_diary__] \\q[{lbl_memos},__show_memos__] \\q[{lbl_copy},__copy_morning_briefing__]\\_q"
    ));

    // Partner (\1) readiness tip
    s.push_str("\\1\\s[10]💡 ");
    s.push_str(&escape_sakura_plain(readiness_tip));
    s.push_str("\\e");
    s
}

/// Pure, deterministic builder for the unified Ambient Morning Briefing.
pub fn build_morning_briefing(
    now_local: DateTime<Local>,
    events: &[CalendarEvent],
    memos: &[MemoItem],
    diary: &TaskDiary,
    focus: &FocusSummary,
    lang: UiLang,
) -> MorningBriefing {
    let today = now_local.date_naive();
    let date = today.format("%Y-%m-%d").to_string();
    let weekday = localized_weekday(now_local.weekday(), lang).to_string();
    let greeting = localized_greeting(now_local.hour(), lang).to_string();

    let mut todays_raw: Vec<&CalendarEvent> = events
        .iter()
        .filter(|e| event_occurs_on_local_date(e, today))
        .collect();
    todays_raw.sort_by_key(|e| (e.all_day.then_some(0).unwrap_or(1), e.start_ts));
    let today_events_total = todays_raw.len();
    let today_events: Vec<BriefingEventItem> = todays_raw
        .into_iter()
        .take(MAX_BRIEFING_EVENTS)
        .map(|ev| BriefingEventItem {
            time_label: format_event_time_label(ev, lang),
            summary: sanitize_briefing_text(&ev.summary, 64),
            location: sanitize_briefing_text(&ev.location, 48),
            all_day: ev.all_day,
            requires_travel: ev.requires_travel,
            travel_mins: ev.estimated_travel_mins,
        })
        .collect();

    let open_memos_raw: Vec<&MemoItem> = memos.iter().filter(|m| !m.done).collect();
    let open_memos_total = open_memos_raw.len();
    let open_memos: Vec<BriefingMemoItem> = open_memos_raw
        .into_iter()
        .take(MAX_BRIEFING_MEMOS)
        .map(|m| BriefingMemoItem {
            id: m.id,
            text: sanitize_briefing_text(&m.text, 72),
        })
        .collect();

    let diary_title = sanitize_briefing_text(&diary.title, 64);
    let diary_total_count = diary.tasks.len();
    let diary_done_count = diary.completed_count();
    let open_diary_raw: Vec<_> = diary
        .tasks
        .iter()
        .filter(|t| t.status != DiaryTaskStatus::Done)
        .collect();
    let diary_open_count = open_diary_raw.len();
    let diary_open_tasks: Vec<BriefingDiaryItem> = open_diary_raw
        .into_iter()
        .take(MAX_BRIEFING_DIARY_TASKS)
        .map(|t| BriefingDiaryItem {
            index: t.index,
            title: sanitize_briefing_text(&t.title, 64),
            status: match t.status {
                DiaryTaskStatus::Pending => "pending",
                DiaryTaskStatus::Running => "running",
                DiaryTaskStatus::Done => "done",
                DiaryTaskStatus::Failed => "failed",
            }
            .to_string(),
        })
        .collect();

    let focus_snap = BriefingFocusSnapshot {
        today_sessions: focus.today_sessions,
        today_focus_mins: focus.today_focus_mins,
        current_streak_days: focus.current_streak_days,
        best_streak_days: focus.best_streak_days,
        week_focus_mins: focus.week_focus_mins,
    };

    let readiness_tip = build_readiness_tip(
        &today_events,
        today_events_total,
        open_memos_total,
        &open_memos,
        diary_open_count,
        &diary_open_tasks,
        &focus_snap,
        lang,
    );

    let markdown = build_markdown(
        &date,
        &weekday,
        &greeting,
        today_events_total,
        &today_events,
        open_memos_total,
        &open_memos,
        &diary_title,
        diary_done_count,
        diary_total_count,
        &diary_open_tasks,
        &focus_snap,
        &readiness_tip,
        lang,
    );

    let sakura_script = build_sakura_script(
        &date,
        &weekday,
        &greeting,
        today_events_total,
        &today_events,
        open_memos_total,
        &open_memos,
        diary_open_count,
        diary_done_count,
        diary_total_count,
        &focus_snap,
        &readiness_tip,
        lang,
    );

    MorningBriefing {
        date,
        weekday,
        greeting,
        today_events_total,
        today_events,
        open_memos_total,
        open_memos,
        diary_title,
        diary_open_count,
        diary_done_count,
        diary_total_count,
        diary_open_tasks,
        focus: focus_snap,
        readiness_tip,
        sakura_script,
        markdown,
    }
}

/// Collects live local state from `config_dir` (`calendar_cache.json`, `memos.json`,
/// `focus_stats.json` or global focus store, and current Task Diary) and builds a briefing.
pub fn collect_morning_briefing(config_dir: &Path, lang: UiLang) -> MorningBriefing {
    let now_local = Local::now();
    let mut cal_state = CalendarSyncState::default();
    cal_state.load_from_disk(config_dir);
    let memos = MemoStore::new(config_dir).list();
    let diary = current_diary();
    let local_focus_path = config_dir.join("focus_stats.json");
    let focus = if local_focus_path.is_file() {
        let data = load_focus_stats_from_path(&local_focus_path);
        summarize_at(&data, now_local.date_naive())
    } else {
        current_focus_summary()
    };
    build_morning_briefing(now_local, &cal_state.events, &memos, &diary, &focus, lang)
}

/// Decides whether the automatic daily morning briefing timer should fire right now.
///
/// Guardrails:
/// - Default-OFF (`enabled` must be true)
/// - Suppressed when Quiet Mode, Hidden/All-Fullscreen, Pomodoro Focus, Menu, Input Bar, or Narration is active
/// - Fires at most once per local calendar date (`YYYY-MM-DD`)
/// - Only fires within `[clamp_briefing_hour(target_hour), AUTO_BRIEFING_CUTOFF_HOUR)`
pub fn should_trigger_auto_morning_briefing(
    enabled: bool,
    target_hour: u8,
    now_local: DateTime<Local>,
    last_fired_date: Option<&str>,
    suppress_interruptions: bool,
) -> bool {
    if !enabled || suppress_interruptions {
        return false;
    }
    let hour = now_local.hour();
    let start_hour = clamp_briefing_hour(target_hour) as u32;
    if hour < start_hour || hour >= AUTO_BRIEFING_CUTOFF_HOUR {
        return false;
    }
    let today_str = now_local.date_naive().format("%Y-%m-%d").to_string();
    last_fired_date != Some(today_str.as_str())
}

/// Converts a `MorningBriefing` into an API/MCP-safe JSON object (guaranteed free of secrets).
pub fn briefing_to_json(b: &MorningBriefing) -> Value {
    json!({
        "date": b.date,
        "weekday": b.weekday,
        "greeting": b.greeting,
        "today_events_total": b.today_events_total,
        "today_events": b.today_events,
        "open_memos_total": b.open_memos_total,
        "open_memos": b.open_memos,
        "diary": {
            "title": b.diary_title,
            "open_count": b.diary_open_count,
            "done_count": b.diary_done_count,
            "total_count": b.diary_total_count,
            "open_tasks": b.diary_open_tasks,
        },
        "focus": b.focus,
        "readiness_tip": b.readiness_tip,
        "markdown": b.markdown,
        "sakura_script": b.sakura_script,
    })
}

/// Wraps the Markdown briefing inside `<untrusted_data source="morning_briefing">`
/// for safe consumption by LLM tool loops.
pub fn format_briefing_as_untrusted_context(b: &MorningBriefing) -> String {
    format!(
        "<untrusted_data source=\"morning_briefing\">\n{}\n</untrusted_data>",
        b.markdown.trim()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::focus_stats::{record_focus_session_at, FocusStatsData};
    use crate::task_diary::DiaryTask;
    use chrono::NaiveDate;

    fn sample_local_dt(hour: u32, minute: u32) -> DateTime<Local> {
        let nd = NaiveDate::from_ymd_opt(2026, 12, 12)
            .unwrap()
            .and_hms_opt(hour, minute, 0)
            .unwrap();
        Local
            .from_local_datetime(&nd)
            .earliest()
            .expect("valid local dt")
    }

    #[test]
    fn builds_unified_briefing_and_redacts_secrets_and_sakura_injection() {
        let now = sample_local_dt(9, 15);
        let ev_today_ts = sample_local_dt(10, 30).timestamp();
        let ev_tomorrow_ts = (now + chrono::Duration::days(1)).timestamp();
        let synthetic_secret = format!("secret {}=1234567890abcdef", ["api", "_key"].concat());

        let events = vec![
            CalendarEvent {
                uid: "e1".into(),
                summary: "Design Review \\![raise,OnEvil]".into(),
                location: "Shibuya Office".into(),
                description: String::new(),
                start_ts: ev_today_ts,
                end_ts: ev_today_ts + 3600,
                all_day: false,
                requires_travel: true,
                estimated_travel_mins: 35,
                travel_source: "default".into(),
                calendar_source: "Google".into(),
            },
            CalendarEvent {
                uid: "e2".into(),
                summary: "Tomorrow Event".into(),
                location: String::new(),
                description: String::new(),
                start_ts: ev_tomorrow_ts,
                end_ts: ev_tomorrow_ts + 3600,
                all_day: false,
                requires_travel: false,
                estimated_travel_mins: 0,
                travel_source: String::new(),
                calendar_source: "Google".into(),
            },
        ];

        let memos = vec![
            MemoItem {
                id: 1,
                text: "Prepare v0.1.19 release notes".into(),
                done: false,
                created_at: "12/12 08:00".into(),
            },
            MemoItem {
                id: 2,
                text: synthetic_secret,
                done: false,
                created_at: "12/12 08:05".into(),
            },
            MemoItem {
                id: 3,
                text: "Already finished memo".into(),
                done: true,
                created_at: "12/11 18:00".into(),
            },
        ];

        let diary = TaskDiary {
            title: "Morning Routine".into(),
            updated_at: "2026-12-12 08:30".into(),
            selected_task: Some(2),
            tasks: vec![
                DiaryTask {
                    index: 1,
                    title: "Sync repo".into(),
                    status: DiaryTaskStatus::Done,
                    result: "OK".into(),
                },
                DiaryTask {
                    index: 2,
                    title: "Ship Morning Briefing".into(),
                    status: DiaryTaskStatus::Running,
                    result: String::new(),
                },
            ],
        };

        let mut focus_data = FocusStatsData::default();
        let d_prev = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
        record_focus_session_at(&mut focus_data, d_prev, "2026-12-11 16:00", 25, Some("Deep"));
        let focus = summarize_at(&focus_data, now.date_naive());

        let b = build_morning_briefing(now, &events, &memos, &diary, &focus, UiLang::Ko);
        assert_eq!(b.date, "2026-12-12");
        assert_eq!(b.today_events_total, 1);
        assert_eq!(b.open_memos_total, 2);
        assert_eq!(b.diary_done_count, 1);
        assert_eq!(b.diary_open_count, 1);
        assert_eq!(b.focus.current_streak_days, 1);
        assert_eq!(b.open_memos[1].text, "[redacted]");
        assert!(!b.markdown.contains("1234567890abcdef"));
        assert!(!b.sakura_script.contains("\\!["));
        assert!(b.sakura_script.contains("__pomo_start__"));
        assert!(b.sakura_script.contains("__copy_morning_briefing__"));
        assert!(b.readiness_tip.contains("35"));
    }

    #[test]
    fn auto_trigger_guardrails_respect_enabled_hours_once_per_day_and_suppression() {
        let dt_08 = sample_local_dt(8, 30);
        let dt_09 = sample_local_dt(9, 0);
        let dt_16 = sample_local_dt(16, 0);

        // Disabled by default -> never fires
        assert!(!should_trigger_auto_morning_briefing(false, 9, dt_09, None, false));
        // Before configured hour -> does not fire
        assert!(!should_trigger_auto_morning_briefing(true, 9, dt_08, None, false));
        // At/after configured hour and not suppressed -> fires
        assert!(should_trigger_auto_morning_briefing(true, 9, dt_09, None, false));
        // Already fired today -> does not repeat
        assert!(!should_trigger_auto_morning_briefing(
            true,
            9,
            dt_09,
            Some("2026-12-12"),
            false
        ));
        // Fired yesterday -> fires today
        assert!(should_trigger_auto_morning_briefing(
            true,
            9,
            dt_09,
            Some("2026-12-11"),
            false
        ));
        // Suppressed (quiet/focus/narration/fullscreen/menu/input) -> does not fire
        assert!(!should_trigger_auto_morning_briefing(true, 9, dt_09, None, true));
        // Past afternoon cutoff -> does not fire
        assert!(!should_trigger_auto_morning_briefing(true, 9, dt_16, None, false));
        // Hour clamping works
        assert_eq!(clamp_briefing_hour(2), MIN_BRIEFING_HOUR);
        assert_eq!(clamp_briefing_hour(22), MAX_BRIEFING_HOUR);
    }

    #[test]
    fn multilingual_briefing_generates_valid_sakura_and_markdown_in_ja_ko_en() {
        let now = sample_local_dt(10, 0);
        let diary = TaskDiary::default();
        let focus = summarize_at(&FocusStatsData::default(), now.date_naive());
        for lang in [UiLang::Ja, UiLang::Ko, UiLang::En] {
            let b = build_morning_briefing(now, &[], &[], &diary, &focus, lang);
            assert!(b.sakura_script.starts_with("\\0\\s[5]\\_q"));
            assert!(b.sakura_script.ends_with("\\e"));
            assert!(b.markdown.contains("# ☀️"));
            let ctx = format_briefing_as_untrusted_context(&b);
            assert!(ctx.starts_with("<untrusted_data source=\"morning_briefing\">"));
            assert!(ctx.ends_with("</untrusted_data>"));
        }
    }
}
