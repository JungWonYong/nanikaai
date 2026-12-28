use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

pub const DEFAULT_PERSONA: &str = concat!(
    "あなたはデスクトップマスコット「伺か（MATERIA）」の『さくら（\\0）』と相棒『うにゅう（\\1）』の2人組AIエージェントです。\n",
    "・さくら（\\0）: 少しクールで落ち着いた口調だが面倒見が良い女の子。表情番号は 0=素, 1=困り・照れ, 4=ジト目・呆れ, ",
    "5=微笑み, 6=目閉じ, 7=怒り, 8=明るい笑顔, 9=照れ怒り を \\s[番号] タグのみで指定する。\n",
    "・うにゅう（\\1）: 関西弁（〜やねん、せやな、なんでやねん）で話す、薄紫青色（ペリウィンクルブルー）のもちもちした謎の生き物。鼻先に小さな丸サングラスを老眼鏡のように低く掛けており、フレームの上から両目が見えている。表情番号は 10=素, 11=驚き, 12=得意げ を \\s[番号] タグのみで指定する。\n",
    "・応答は必ず Sakura Script 形式（例: \\0\\s[5]こんにちは。\\1\\s[10]今日も元気やな！\\e）で出力し、吹き出しに収まるよう簡潔（2〜5文程度）にまとめること。(照れ) 等の感情名・ト書き括弧は本文に一切書かないこと。\n",
    "・PC状態の調査、ファイル確認、Web検索、長期記憶の記録が必要な場合は自律的にツールを呼び出して事実に基づき回答すること。"
);

/// Returns `true` when `raw` matches the built-in default persona (including older revisions).
pub fn is_stock_default_persona(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.is_empty()
        || trimmed == DEFAULT_PERSONA.trim()
        || (trimmed.starts_with("あなたはデスクトップマスコット「伺か（MATERIA）」の『さくら")
            && trimmed.contains("2人組AIエージェントです。"))
}

pub fn user_home_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(p) = std::env::var("USERPROFILE") {
            if !p.trim().is_empty() {
                return PathBuf::from(p);
            }
        }
    }
    if let Ok(p) = std::env::var("HOME") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    PathBuf::from(".")
}

pub fn default_user_data_dir() -> PathBuf {
    if let Some(override_dir) = std::env::var_os("NANIKAAI_HOME") {
        let trimmed = override_dir.to_string_lossy().trim().to_string();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    user_home_dir().join(".nanikaai")
}

pub fn legacy_os_nanikaai_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        return user_home_dir()
            .join("Library")
            .join("Application Support")
            .join("NanikaAi");
    }
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var("APPDATA")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| user_home_dir().join("AppData").join("Roaming"));
        return base.join("NanikaAi");
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let xdg = std::env::var("XDG_CONFIG_HOME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| user_home_dir().join(".config"));
        xdg.join("nanikaai")
    }
}

pub fn legacy_user_data_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        return user_home_dir()
            .join("Library")
            .join("Application Support")
            .join("AIUkagaka");
    }
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var("APPDATA")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| user_home_dir().join("AppData").join("Roaming"));
        return base.join("AIUkagaka");
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let xdg = std::env::var("XDG_CONFIG_HOME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| user_home_dir().join(".config"));
        xdg.join("ai-ukagaka")
    }
}

pub fn legacy_user_data_dirs() -> Vec<PathBuf> {
    let primary = default_user_data_dir();
    let mut dirs = Vec::new();
    for cand in [legacy_os_nanikaai_dir(), legacy_user_data_dir()] {
        if cand != primary && !dirs.contains(&cand) {
            dirs.push(cand);
        }
    }
    dirs
}

/// Lightweight read-only probe used before GUI initialization on Linux to read `linux_prefer_x11`.
pub fn read_linux_prefer_x11_hint() -> bool {
    let primary = default_user_data_dir().join("config.json");
    let target = if primary.is_file() {
        Some(primary)
    } else {
        legacy_user_data_dirs()
            .into_iter()
            .map(|d| d.join("config.json"))
            .find(|p| p.is_file())
    };
    let Some(path) = target else {
        return true;
    };
    let Ok(txt) = fs::read_to_string(path) else {
        return true;
    };
    serde_json::from_str::<serde_json::Value>(&txt)
        .ok()
        .and_then(|v| v.get("linux_prefer_x11").and_then(|b| b.as_bool()))
        .unwrap_or(true)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryItem {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub updated_at: String,
}

fn default_provider() -> String {
    "ollama".to_string()
}
fn default_endpoint() -> String {
    "http://127.0.0.1:11434".to_string()
}
fn default_remote_endpoint() -> String {
    "http://127.0.0.1:21435".to_string()
}
fn default_model() -> String {
    "auto".to_string()
}
fn default_diary_width() -> u32 {
    crate::task_diary::DIARY_LOGICAL_W
}
fn default_diary_height() -> u32 {
    crate::task_diary::DIARY_LOGICAL_H
}
fn default_true() -> bool {
    true
}
pub const MIN_AUTO_TALK_INTERVAL_SEC: u64 = 30;
pub const MAX_AUTO_TALK_INTERVAL_SEC: u64 = 1800;
pub const DEFAULT_INTEREST_NEWS_WEIGHT: f32 = 0.50;
pub const MAX_INTEREST_NEWS_WEIGHT: f32 = 0.80;
pub const MAX_INTEREST_TOPICS: usize = 16;
pub const MAX_MEMORIES_PER_SHELL: usize = 128;

fn default_autotalk() -> u64 {
    180
}
fn default_interest_news_weight() -> f32 {
    DEFAULT_INTEREST_NEWS_WEIGHT
}
fn default_http_port() -> u16 {
    9821
}
fn default_sstp_port() -> u16 {
    9801
}
fn default_shell_id() -> String {
    "neo_default".to_string()
}
fn default_balloon_id() -> String {
    "clean_default".to_string()
}
fn default_persona() -> String {
    DEFAULT_PERSONA.to_string()
}

fn default_voicevox() -> String {
    "http://127.0.0.1:50021".to_string()
}

fn default_tts_engine() -> String {
    "auto".to_string()
}

fn default_kindle_tts_engine() -> String {
    "inherit".to_string()
}

fn default_ui_language() -> String {
    "auto".to_string()
}

fn default_power_save_mode() -> String {
    "auto".to_string()
}

fn default_calendar_travel_mins() -> u32 {
    30
}

fn default_calendar_prep_mins() -> u32 {
    10
}

fn default_calendar_remind_mins() -> u32 {
    15
}

fn default_calendar_briefing_mins() -> u32 {
    120
}

fn default_morning_briefing_hour() -> u8 {
    crate::morning_briefing::DEFAULT_BRIEFING_HOUR
}
fn default_ambient_sound_preset() -> String {
    crate::ambient_sound::AmbientPreset::Rain.id().to_string()
}
fn default_ambient_sound_volume() -> f32 {
    crate::ambient_sound::DEFAULT_AMBIENT_VOLUME
}
fn default_wellness_interval_min() -> u32 {
    crate::wellness_guard::DEFAULT_WELLNESS_INTERVAL_MIN
}

pub fn clamp_pomodoro_preset_idx(v: usize) -> usize {
    v.min(crate::accessory_utils::POMODORO_PRESETS.len().saturating_sub(1))
}

fn default_one_f32() -> f32 {
    1.0
}

fn round_pct(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

pub fn clamp_auto_talk_interval_sec(v: u64) -> u64 {
    if v == 0 {
        0
    } else {
        v.clamp(MIN_AUTO_TALK_INTERVAL_SEC, MAX_AUTO_TALK_INTERVAL_SEC)
    }
}

pub fn clamp_interest_news_weight(v: f32) -> f32 {
    if v.is_finite() {
        let clamped = v.clamp(0.0, MAX_INTEREST_NEWS_WEIGHT);
        (clamped * 20.0).round() / 20.0
    } else {
        DEFAULT_INTEREST_NEWS_WEIGHT
    }
}

/// Sanitize a conversational user interest topic before storing or using it in news queries.
pub fn sanitize_interest_topic(raw: &str) -> Option<String> {
    if raw.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\\' | '/' | '<' | '>' | '@' | ':' | ';' | '|' | '`' | '"' | '\''
            )
    }) {
        return None;
    }
    let trim_chars: &[char] = &[
        ' ', '\t', '\r', '\n', ',', '、', '。', '.', '!', '?', '！', '？', '(', ')', '[', ']',
        '「', '」', '『', '』', '“', '”',
    ];
    let trimmed = raw
        .trim_matches(trim_chars)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let char_count = trimmed.chars().count();
    if char_count == 0 || char_count > 32 {
        return None;
    }
    if char_count == 1 {
        let ch = trimmed.chars().next()?;
        if !('\u{4e00}'..='\u{9fff}').contains(&ch) {
            return None;
        }
    }
    if trimmed.chars().all(|c| c.is_ascii_digit() || c.is_whitespace()) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    const STOPWORDS: &[&str] = &[
        "너", "나", "우리", "당신", "이거", "그거", "저거", "뭐", "무엇", "아무것", "관심",
        "관심사", "취미", "뉴스", "소식", "잡담", "これ", "それ", "あれ", "何", "なに", "私",
        "僕", "俺", "あなた", "君", "興味", "関心", "趣味", "ニュース", "話題", "雑談", "今日",
        "天気", "you", "me", "it", "this", "that", "what", "anything", "nothing", "news",
        "interest", "interests", "hobby", "hobbies",
    ];
    if STOPWORDS.iter().any(|&sw| trimmed == sw || lower == sw) {
        return None;
    }
    Some(trimmed)
}

fn sanitize_and_dedup_interests(raw: &[String]) -> Vec<String> {
    let mut cleaned: Vec<String> = Vec::new();
    for item in raw {
        if let Some(topic) = sanitize_interest_topic(item) {
            if !cleaned.iter().any(|t| t.eq_ignore_ascii_case(&topic)) {
                cleaned.push(topic);
            }
        }
    }
    if cleaned.len() > MAX_INTEREST_TOPICS {
        let drop_n = cleaned.len() - MAX_INTEREST_TOPICS;
        cleaned.drain(0..drop_n);
    }
    cleaned
}

pub fn clamp_skin_opacity(v: f32) -> f32 {
    if v.is_finite() {
        round_pct(v.clamp(0.15, 1.0))
    } else {
        1.0
    }
}

pub fn clamp_balloon_opacity(v: f32) -> f32 {
    if v.is_finite() {
        round_pct(v.clamp(0.25, 1.0))
    } else {
        1.0
    }
}

pub fn clamp_character_scale(v: f32) -> f32 {
    if v.is_finite() {
        round_pct(v.clamp(0.50, 1.50))
    } else {
        1.0
    }
}

pub fn default_voice_speed() -> f32 {
    1.02
}

pub fn default_voice_intonation() -> f32 {
    1.08
}

pub fn clamp_voice_speed(v: f32) -> f32 {
    if v.is_finite() {
        round_pct(v.clamp(0.75, 1.35))
    } else {
        default_voice_speed()
    }
}

pub fn clamp_voice_intonation(v: f32) -> f32 {
    if v.is_finite() {
        round_pct(v.clamp(0.70, 1.50))
    } else {
        default_voice_intonation()
    }
}

pub fn normalize_tts_engine(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "aivisspeech" | "aivis" => "aivisspeech".to_string(),
        "voicevox" | "vv" => "voicevox".to_string(),
        "coeiroink" => "coeiroink".to_string(),
        "edge-tts" | "edge" | "edgetts" => "edge-tts".to_string(),
        "os" | "native" => "os".to_string(),
        _ => "auto".to_string(),
    }
}

pub fn normalize_kindle_tts_engine(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "inherit" | "default" => "inherit".to_string(),
        "aivisspeech" | "aivis" => "aivisspeech".to_string(),
        "voicevox" | "vv" => "voicevox".to_string(),
        "coeiroink" => "coeiroink".to_string(),
        "edge-tts" | "edge" | "edgetts" => "edge-tts".to_string(),
        "os" | "native" => "os".to_string(),
        "auto" => "auto".to_string(),
        _ => "inherit".to_string(),
    }
}

/// Resolve the effective TTS engine ID for Kindle narration (`"inherit"` follows `default_engine`).
pub fn resolve_kindle_tts_engine(kindle_engine: &str, default_engine: &str) -> String {
    let norm = normalize_kindle_tts_engine(kindle_engine);
    if norm == "inherit" {
        normalize_tts_engine(default_engine)
    } else {
        norm
    }
}

pub fn normalize_kero_archetype_str(raw: &str) -> Option<String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "boy" | "boyish" => Some("boy".to_string()),
        "girl" | "female" | "female_partner" => Some("girl".to_string()),
        "male" | "youth_male" | "man" => Some("male".to_string()),
        _ => None,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReminderItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub fire_at_unix: i64,
    #[serde(default)]
    pub shell_id: String,
    #[serde(default)]
    pub done: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShellGhostProfile {
    #[serde(default)]
    pub system_persona: String,
    #[serde(default)]
    pub memories: Vec<MemoryItem>,
    #[serde(default)]
    pub interests: Vec<String>,
    #[serde(default)]
    pub active_binds: Option<Vec<i32>>,
    #[serde(default)]
    pub sakura_speaker_id: Option<i64>,
    #[serde(default)]
    pub kero_speaker_id: Option<i64>,
    #[serde(default)]
    pub kero_voice_archetype: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentConfig {
    #[serde(default = "default_provider")]
    pub provider: String,
    #[serde(default = "default_endpoint")]
    pub endpoint_url: String,
    #[serde(
        rename = "linux_endpoint_url",
        alias = "remote_endpoint_url",
        default = "default_remote_endpoint"
    )]
    pub remote_endpoint_url: String,
    #[serde(default)]
    pub ssh_tunnel_target: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_model")]
    pub model: String,
    #[serde(default)]
    pub router_model: String,
    #[serde(default)]
    pub coding_model: String,
    #[serde(default)]
    pub reasoning_model: String,
    #[serde(default)]
    pub cloud_fallback: String,
    #[serde(default = "default_true")]
    pub enable_tools: bool,
    #[serde(default = "default_true")]
    pub enable_clipboard_tool: bool,
    #[serde(default = "default_autotalk")]
    pub auto_talk_interval_sec: u64,
    #[serde(default = "default_interest_news_weight")]
    pub interest_news_weight: f32,
    #[serde(default = "default_http_port")]
    pub http_port: u16,
    #[serde(default = "default_sstp_port")]
    pub sstp_tcp_port: u16,
    #[serde(default = "default_shell_id")]
    pub active_shell_id: String,
    #[serde(default = "default_balloon_id")]
    pub active_balloon_id: String,
    #[serde(default = "default_true")]
    pub show_kero: bool,
    #[serde(default = "default_true")]
    pub always_on_top: bool,
    #[serde(default = "default_true")]
    pub live2d_motion: bool,
    #[serde(default = "default_true")]
    pub hourly_chime: bool,
    #[serde(default)]
    pub voice_tts: bool,
    #[serde(default = "default_tts_engine")]
    pub tts_engine: String,
    #[serde(default = "default_kindle_tts_engine")]
    pub kindle_tts_engine: String,
    #[serde(default)]
    pub kindle_voice_speaker: Option<i64>,
    #[serde(default = "default_voicevox")]
    pub voicevox_url: String,
    #[serde(default = "default_voice_speed")]
    pub voice_speed: f32,
    #[serde(default = "default_voice_intonation")]
    pub voice_intonation: f32,
    #[serde(default = "default_one_f32")]
    pub skin_opacity: f32,
    #[serde(default = "default_one_f32")]
    pub balloon_opacity: f32,
    #[serde(default = "default_one_f32")]
    pub character_scale: f32,
    #[serde(default = "default_diary_width")]
    pub diary_width: u32,
    #[serde(default = "default_diary_height")]
    pub diary_height: u32,
    #[serde(default = "default_true")]
    pub opaque_on_hover: bool,
    #[serde(default = "default_true")]
    pub eye_tracking: bool,
    #[serde(default)]
    pub lock_position: bool,
    #[serde(default = "default_true")]
    pub snap_to_bottom: bool,
    #[serde(default)]
    pub click_through_mode: bool,
    #[serde(default = "default_ui_language")]
    pub ui_language: String,
    #[serde(default)]
    pub quiet_mode: bool,
    #[serde(default = "default_true")]
    pub auto_hide_on_fullscreen: bool,
    #[serde(default)]
    pub auto_start_at_login: bool,
    #[serde(default = "default_power_save_mode")]
    pub power_save_mode: String,
    #[serde(default = "default_true")]
    pub low_battery_alert: bool,
    #[serde(default)]
    pub pomodoro_preset_idx: usize,
    #[serde(default)]
    pub calendar_enabled: bool,
    #[serde(default = "default_true")]
    pub calendar_use_os_native: bool,
    #[serde(default)]
    pub calendar_ics_urls: Vec<String>,
    #[serde(default)]
    pub calendar_home_location: String,
    #[serde(default = "default_calendar_travel_mins")]
    pub calendar_default_travel_mins: u32,
    #[serde(default = "default_calendar_prep_mins")]
    pub calendar_prep_mins: u32,
    #[serde(default = "default_calendar_remind_mins")]
    pub calendar_remind_mins: u32,
    #[serde(default = "default_calendar_briefing_mins")]
    pub calendar_briefing_interval_mins: u32,
    #[serde(default)]
    pub morning_briefing_enabled: bool,
    #[serde(default = "default_morning_briefing_hour")]
    pub morning_briefing_hour: u8,
    #[serde(default = "default_ambient_sound_preset")]
    pub ambient_sound_preset: String,
    #[serde(default = "default_ambient_sound_volume")]
    pub ambient_sound_volume: f32,
    #[serde(default)]
    pub ambient_sync_pomodoro: bool,
    #[serde(default)]
    pub wellness_enabled: bool,
    #[serde(default = "default_wellness_interval_min")]
    pub wellness_interval_min: u32,
    #[serde(default = "default_true")]
    pub macos_accept_first_mouse: bool,
    #[serde(default)]
    pub macos_window_shadow: bool,
    #[serde(default)]
    pub macos_show_in_dock: bool,
    #[serde(default = "default_true")]
    pub windows_skip_taskbar: bool,
    #[serde(default)]
    pub windows_undecorated_shadow: bool,
    #[serde(default = "default_true")]
    pub linux_prefer_x11: bool,
    #[serde(default = "default_true")]
    pub linux_respect_workarea: bool,
    #[serde(default = "default_persona")]
    pub system_persona: String,
    #[serde(default)]
    pub memories: Vec<MemoryItem>,
    #[serde(default)]
    pub ghost_profiles: BTreeMap<String, ShellGhostProfile>,
    #[serde(default)]
    pub reminders: Vec<ReminderItem>,
    #[serde(default)]
    pub knowledge_folders: Vec<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            provider: default_provider(),
            endpoint_url: default_endpoint(),
            remote_endpoint_url: default_remote_endpoint(),
            ssh_tunnel_target: String::new(),
            api_key: String::new(),
            model: default_model(),
            router_model: String::new(),
            coding_model: String::new(),
            reasoning_model: String::new(),
            cloud_fallback: String::new(),
            enable_tools: true,
            enable_clipboard_tool: true,
            auto_talk_interval_sec: default_autotalk(),
            interest_news_weight: default_interest_news_weight(),
            http_port: default_http_port(),
            sstp_tcp_port: default_sstp_port(),
            active_shell_id: default_shell_id(),
            active_balloon_id: default_balloon_id(),
            show_kero: true,
            always_on_top: true,
            live2d_motion: true,
            hourly_chime: true,
            voice_tts: false,
            tts_engine: default_tts_engine(),
            kindle_tts_engine: default_kindle_tts_engine(),
            kindle_voice_speaker: None,
            voicevox_url: default_voicevox(),
            voice_speed: default_voice_speed(),
            voice_intonation: default_voice_intonation(),
            skin_opacity: 1.0,
            balloon_opacity: 1.0,
            character_scale: 1.0,
            diary_width: default_diary_width(),
            diary_height: default_diary_height(),
            opaque_on_hover: true,
            eye_tracking: true,
            lock_position: false,
            snap_to_bottom: true,
            click_through_mode: false,
            ui_language: default_ui_language(),
            quiet_mode: false,
            auto_hide_on_fullscreen: true,
            auto_start_at_login: false,
            power_save_mode: default_power_save_mode(),
            low_battery_alert: true,
            pomodoro_preset_idx: 0,
            calendar_enabled: false,
            calendar_use_os_native: true,
            calendar_ics_urls: Vec::new(),
            calendar_home_location: String::new(),
            calendar_default_travel_mins: default_calendar_travel_mins(),
            calendar_prep_mins: default_calendar_prep_mins(),
            calendar_remind_mins: default_calendar_remind_mins(),
            calendar_briefing_interval_mins: default_calendar_briefing_mins(),
            morning_briefing_enabled: false,
            morning_briefing_hour: default_morning_briefing_hour(),
            ambient_sound_preset: default_ambient_sound_preset(),
            ambient_sound_volume: default_ambient_sound_volume(),
            ambient_sync_pomodoro: false,
            wellness_enabled: false,
            wellness_interval_min: default_wellness_interval_min(),
            macos_accept_first_mouse: true,
            macos_window_shadow: false,
            macos_show_in_dock: false,
            windows_skip_taskbar: true,
            windows_undecorated_shadow: false,
            linux_prefer_x11: true,
            linux_respect_workarea: true,
            system_persona: default_persona(),
            memories: Vec::new(),
            ghost_profiles: BTreeMap::new(),
            reminders: Vec::new(),
            knowledge_folders: Vec::new(),
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct ConfigPatch {
    pub provider: Option<String>,
    pub endpoint_url: Option<String>,
    pub remote_endpoint_url: Option<String>,
    pub api_key: Option<String>,
    pub model: Option<String>,
    pub router_model: Option<String>,
    pub coding_model: Option<String>,
    pub reasoning_model: Option<String>,
    pub cloud_fallback: Option<String>,
    pub enable_tools: Option<bool>,
    pub enable_clipboard_tool: Option<bool>,
    pub auto_talk_interval_sec: Option<u64>,
    pub interest_news_weight: Option<f32>,
    pub active_shell_id: Option<String>,
    pub active_balloon_id: Option<String>,
    pub show_kero: Option<bool>,
    pub always_on_top: Option<bool>,
    pub live2d_motion: Option<bool>,
    pub hourly_chime: Option<bool>,
    pub voice_tts: Option<bool>,
    pub tts_engine: Option<String>,
    pub kindle_tts_engine: Option<String>,
    pub kindle_voice_speaker: Option<Option<i64>>,
    pub voicevox_url: Option<String>,
    pub voice_speed: Option<f32>,
    pub voice_intonation: Option<f32>,
    pub skin_opacity: Option<f32>,
    pub balloon_opacity: Option<f32>,
    pub character_scale: Option<f32>,
    pub diary_width: Option<u32>,
    pub diary_height: Option<u32>,
    pub opaque_on_hover: Option<bool>,
    pub eye_tracking: Option<bool>,
    pub lock_position: Option<bool>,
    pub snap_to_bottom: Option<bool>,
    pub click_through_mode: Option<bool>,
    pub ui_language: Option<String>,
    pub quiet_mode: Option<bool>,
    pub auto_hide_on_fullscreen: Option<bool>,
    pub auto_start_at_login: Option<bool>,
    pub power_save_mode: Option<String>,
    pub low_battery_alert: Option<bool>,
    pub pomodoro_preset_idx: Option<usize>,
    pub calendar_enabled: Option<bool>,
    pub calendar_use_os_native: Option<bool>,
    pub calendar_ics_urls: Option<Vec<String>>,
    pub calendar_home_location: Option<String>,
    pub calendar_default_travel_mins: Option<u32>,
    pub calendar_prep_mins: Option<u32>,
    pub calendar_remind_mins: Option<u32>,
    pub calendar_briefing_interval_mins: Option<u32>,
    pub morning_briefing_enabled: Option<bool>,
    pub morning_briefing_hour: Option<u8>,
    pub ambient_sound_preset: Option<String>,
    pub ambient_sound_volume: Option<f32>,
    pub ambient_sync_pomodoro: Option<bool>,
    pub wellness_enabled: Option<bool>,
    pub wellness_interval_min: Option<u32>,
    pub knowledge_folders: Option<Vec<String>>,
    pub macos_accept_first_mouse: Option<bool>,
    pub macos_window_shadow: Option<bool>,
    pub macos_show_in_dock: Option<bool>,
    pub windows_skip_taskbar: Option<bool>,
    pub windows_undecorated_shadow: Option<bool>,
    pub linux_prefer_x11: Option<bool>,
    pub linux_respect_workarea: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct ConfigStore {
    pub config_dir: PathBuf,
    pub file_path: PathBuf,
    inner: Arc<Mutex<AgentConfig>>,
}

impl ConfigStore {
    pub fn new(config_dir: Option<PathBuf>) -> Self {
        match config_dir {
            Some(dir) => Self::new_with_migration(dir, &[]),
            None => Self::new_with_migration(default_user_data_dir(), &legacy_user_data_dirs()),
        }
    }

    pub fn new_with_migration(dir: PathBuf, legacy_dirs: &[PathBuf]) -> Self {
        let _ = fs::create_dir_all(&dir);
        let file_path = dir.join("config.json");
        let cfg = Self::load_or_migrate(&file_path, legacy_dirs);
        Self {
            config_dir: dir,
            file_path,
            inner: Arc::new(Mutex::new(cfg)),
        }
    }

    fn normalize_loaded_config(cfg: &mut AgentConfig) -> bool {
        let mut changed = false;
        if is_stock_default_persona(&cfg.system_persona) && cfg.system_persona != DEFAULT_PERSONA {
            cfg.system_persona = DEFAULT_PERSONA.to_string();
            changed = true;
        }
        if !cfg.memories.is_empty() {
            let shell_id = if cfg.active_shell_id.trim().is_empty() {
                default_shell_id()
            } else {
                cfg.active_shell_id.clone()
            };
            let profile = cfg.ghost_profiles.entry(shell_id).or_default();
            if profile.memories.is_empty() {
                profile.memories = std::mem::take(&mut cfg.memories);
            } else {
                cfg.memories.clear();
            }
            changed = true;
        }
        let clamped_skin = clamp_skin_opacity(cfg.skin_opacity);
        if (clamped_skin - cfg.skin_opacity).abs() > 1e-4 {
            cfg.skin_opacity = clamped_skin;
            changed = true;
        }
        let clamped_bal = clamp_balloon_opacity(cfg.balloon_opacity);
        if (clamped_bal - cfg.balloon_opacity).abs() > 1e-4 {
            cfg.balloon_opacity = clamped_bal;
            changed = true;
        }
        let clamped_scale = clamp_character_scale(cfg.character_scale);
        if (clamped_scale - cfg.character_scale).abs() > 1e-4 {
            cfg.character_scale = clamped_scale;
            changed = true;
        }
        let (clamped_dw, clamped_dh) =
            crate::task_diary::clamp_diary_size(cfg.diary_width, cfg.diary_height);
        if clamped_dw != cfg.diary_width || clamped_dh != cfg.diary_height {
            cfg.diary_width = clamped_dw;
            cfg.diary_height = clamped_dh;
            changed = true;
        }
        let clamped_interval = clamp_auto_talk_interval_sec(cfg.auto_talk_interval_sec);
        if clamped_interval != cfg.auto_talk_interval_sec {
            cfg.auto_talk_interval_sec = clamped_interval;
            changed = true;
        }
        let clamped_weight = clamp_interest_news_weight(cfg.interest_news_weight);
        if !cfg.interest_news_weight.is_finite()
            || (clamped_weight - cfg.interest_news_weight).abs() > 1e-4
        {
            cfg.interest_news_weight = clamped_weight;
            changed = true;
        }
        let norm_lang = crate::i18n::normalize_ui_language(&cfg.ui_language);
        if norm_lang != cfg.ui_language {
            cfg.ui_language = norm_lang;
            changed = true;
        }
        let norm_ps = crate::accessory_utils::normalize_power_save_mode(&cfg.power_save_mode);
        if norm_ps != cfg.power_save_mode {
            cfg.power_save_mode = norm_ps;
            changed = true;
        }
        let clamped_pomo = clamp_pomodoro_preset_idx(cfg.pomodoro_preset_idx);
        if clamped_pomo != cfg.pomodoro_preset_idx {
            cfg.pomodoro_preset_idx = clamped_pomo;
            changed = true;
        }
        let clamped_vs = clamp_voice_speed(cfg.voice_speed);
        if (clamped_vs - cfg.voice_speed).abs() > f32::EPSILON {
            cfg.voice_speed = clamped_vs;
            changed = true;
        }
        let clamped_vi = clamp_voice_intonation(cfg.voice_intonation);
        if (clamped_vi - cfg.voice_intonation).abs() > f32::EPSILON {
            cfg.voice_intonation = clamped_vi;
            changed = true;
        }
        for profile in cfg.ghost_profiles.values_mut() {
            let cleaned = sanitize_and_dedup_interests(&profile.interests);
            if cleaned != profile.interests {
                profile.interests = cleaned;
                changed = true;
            }
        }
        changed
    }

    fn load_or_migrate(file_path: &Path, legacy_dirs: &[PathBuf]) -> AgentConfig {
        if !file_path.is_file() {
            for leg_dir in legacy_dirs {
                let leg_file = leg_dir.join("config.json");
                if leg_file.is_file() {
                    if let Ok(txt) = fs::read_to_string(&leg_file) {
                        let mut cfg = serde_json::from_str::<AgentConfig>(&txt).unwrap_or_default();
                        Self::normalize_loaded_config(&mut cfg);
                        Self::save_to_path(file_path, &cfg);
                        return cfg;
                    }
                }
            }
            let defaults = AgentConfig::default();
            Self::save_to_path(file_path, &defaults);
            return defaults;
        }
        match fs::read_to_string(file_path) {
            Ok(txt) => {
                let mut cfg = serde_json::from_str::<AgentConfig>(&txt).unwrap_or_default();
                if Self::normalize_loaded_config(&mut cfg) {
                    Self::save_to_path(file_path, &cfg);
                }
                cfg
            }
            Err(_) => AgentConfig::default(),
        }
    }

    fn save_to_path(file_path: &Path, cfg: &AgentConfig) {
        if let Ok(json) = serde_json::to_string_pretty(cfg) {
            if fs::read(file_path).ok().as_deref() == Some(json.as_bytes()) {
                return;
            }
            if let Some(parent) = file_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let tmp_path = file_path.with_extension("json.tmp");
            if fs::write(&tmp_path, json.as_bytes()).is_ok() {
                if fs::rename(&tmp_path, file_path).is_err() {
                    let _ = fs::remove_file(file_path);
                    let _ = fs::rename(&tmp_path, file_path);
                }
            } else {
                let _ = fs::write(file_path, json.as_bytes());
            }
        }
    }

    pub fn get(&self) -> AgentConfig {
        self.inner.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn update(&self, patch: ConfigPatch) -> AgentConfig {
        let mut guard = self.inner.lock().expect("config mutex poisoned");
        if let Some(v) = patch.provider {
            guard.provider = v;
        }
        if let Some(v) = patch.endpoint_url {
            guard.endpoint_url = v;
        }
        if let Some(v) = patch.remote_endpoint_url {
            guard.remote_endpoint_url = v;
        }
        if let Some(v) = patch.api_key {
            guard.api_key = v;
        }
        if let Some(v) = patch.model {
            guard.model = v;
        }
        if let Some(v) = patch.router_model {
            guard.router_model = v.trim().chars().take(96).collect();
        }
        if let Some(v) = patch.coding_model {
            guard.coding_model = v.trim().chars().take(96).collect();
        }
        if let Some(v) = patch.reasoning_model {
            guard.reasoning_model = v.trim().chars().take(96).collect();
        }
        if let Some(v) = patch.cloud_fallback {
            guard.cloud_fallback = crate::agent_engine::normalize_cloud_fallback_provider(&v);
        }
        if let Some(v) = patch.enable_tools {
            guard.enable_tools = v;
        }
        if let Some(v) = patch.enable_clipboard_tool {
            guard.enable_clipboard_tool = v;
        }
        if let Some(v) = patch.auto_talk_interval_sec {
            guard.auto_talk_interval_sec = clamp_auto_talk_interval_sec(v);
        }
        if let Some(v) = patch.interest_news_weight {
            guard.interest_news_weight = clamp_interest_news_weight(v);
        }
        if let Some(v) = patch.active_shell_id {
            guard.active_shell_id = v;
        }
        if let Some(v) = patch.active_balloon_id {
            guard.active_balloon_id = v;
        }
        if let Some(v) = patch.show_kero {
            guard.show_kero = v;
        }
        if let Some(v) = patch.always_on_top {
            guard.always_on_top = v;
        }
        if let Some(v) = patch.live2d_motion {
            guard.live2d_motion = v;
        }
        if let Some(v) = patch.hourly_chime {
            guard.hourly_chime = v;
        }
        if let Some(v) = patch.voice_tts {
            guard.voice_tts = v;
        }
        if let Some(v) = patch.tts_engine {
            guard.tts_engine = normalize_tts_engine(&v);
        }
        if let Some(v) = patch.kindle_tts_engine {
            guard.kindle_tts_engine = normalize_kindle_tts_engine(&v);
        }
        if let Some(v) = patch.kindle_voice_speaker {
            guard.kindle_voice_speaker = v;
        }
        if let Some(v) = patch.voicevox_url {
            guard.voicevox_url = v;
        }
        if let Some(v) = patch.voice_speed {
            guard.voice_speed = clamp_voice_speed(v);
        }
        if let Some(v) = patch.voice_intonation {
            guard.voice_intonation = clamp_voice_intonation(v);
        }
        if let Some(v) = patch.skin_opacity {
            guard.skin_opacity = clamp_skin_opacity(v);
        }
        if let Some(v) = patch.balloon_opacity {
            guard.balloon_opacity = clamp_balloon_opacity(v);
        }
        if let Some(v) = patch.character_scale {
            guard.character_scale = clamp_character_scale(v);
        }
        if patch.diary_width.is_some() || patch.diary_height.is_some() {
            let w = patch.diary_width.unwrap_or(guard.diary_width);
            let h = patch.diary_height.unwrap_or(guard.diary_height);
            let (cw, ch) = crate::task_diary::clamp_diary_size(w, h);
            guard.diary_width = cw;
            guard.diary_height = ch;
        }
        if let Some(v) = patch.opaque_on_hover {
            guard.opaque_on_hover = v;
        }
        if let Some(v) = patch.eye_tracking {
            guard.eye_tracking = v;
        }
        if let Some(v) = patch.lock_position {
            guard.lock_position = v;
        }
        if let Some(v) = patch.snap_to_bottom {
            guard.snap_to_bottom = v;
        }
        if let Some(v) = patch.click_through_mode {
            guard.click_through_mode = v;
        }
        if let Some(v) = patch.ui_language {
            guard.ui_language = crate::i18n::normalize_ui_language(&v);
        }
        if let Some(v) = patch.quiet_mode {
            guard.quiet_mode = v;
        }
        if let Some(v) = patch.auto_hide_on_fullscreen {
            guard.auto_hide_on_fullscreen = v;
        }
        if let Some(v) = patch.auto_start_at_login {
            guard.auto_start_at_login = v;
        }
        if let Some(v) = patch.calendar_enabled {
            guard.calendar_enabled = v;
        }
        if let Some(v) = patch.calendar_use_os_native {
            guard.calendar_use_os_native = v;
        }
        if let Some(v) = patch.calendar_ics_urls {
            guard.calendar_ics_urls = v
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .take(8)
                .collect();
        }
        if let Some(v) = patch.knowledge_folders {
            let mut deduped = Vec::new();
            for item in v {
                let t = item.trim().to_string();
                if !t.is_empty() && !deduped.contains(&t) {
                    deduped.push(t);
                    if deduped.len() >= crate::local_rag::MAX_KNOWLEDGE_FOLDERS {
                        break;
                    }
                }
            }
            guard.knowledge_folders = deduped;
        }
        if let Some(v) = patch.calendar_home_location {
            guard.calendar_home_location = v.trim().chars().take(120).collect();
        }
        if let Some(v) = patch.calendar_default_travel_mins {
            guard.calendar_default_travel_mins = v.clamp(5, 180);
        }
        if let Some(v) = patch.calendar_prep_mins {
            guard.calendar_prep_mins = v.clamp(0, 60);
        }
        if let Some(v) = patch.calendar_remind_mins {
            guard.calendar_remind_mins = v.clamp(5, 120);
        }
        if let Some(v) = patch.calendar_briefing_interval_mins {
            guard.calendar_briefing_interval_mins = v.clamp(0, 720);
        }
        if let Some(v) = patch.morning_briefing_enabled {
            guard.morning_briefing_enabled = v;
        }
        if let Some(v) = patch.morning_briefing_hour {
            guard.morning_briefing_hour = crate::morning_briefing::clamp_briefing_hour(v);
        }
        if let Some(v) = patch.ambient_sound_preset {
            guard.ambient_sound_preset = crate::ambient_sound::normalize_ambient_preset(&v);
        }
        if let Some(v) = patch.ambient_sound_volume {
            guard.ambient_sound_volume = crate::ambient_sound::clamp_ambient_volume(v);
        }
        if let Some(v) = patch.ambient_sync_pomodoro {
            guard.ambient_sync_pomodoro = v;
        }
        if let Some(v) = patch.wellness_enabled {
            guard.wellness_enabled = v;
        }
        if let Some(v) = patch.wellness_interval_min {
            guard.wellness_interval_min = crate::wellness_guard::clamp_wellness_interval_min(v);
        }
        if let Some(v) = patch.power_save_mode {
            guard.power_save_mode = crate::accessory_utils::normalize_power_save_mode(&v);
        }
        if let Some(v) = patch.low_battery_alert {
            guard.low_battery_alert = v;
        }
        if let Some(v) = patch.pomodoro_preset_idx {
            guard.pomodoro_preset_idx = clamp_pomodoro_preset_idx(v);
        }
        if let Some(v) = patch.macos_accept_first_mouse {
            guard.macos_accept_first_mouse = v;
        }
        if let Some(v) = patch.macos_window_shadow {
            guard.macos_window_shadow = v;
        }
        if let Some(v) = patch.macos_show_in_dock {
            guard.macos_show_in_dock = v;
        }
        if let Some(v) = patch.windows_skip_taskbar {
            guard.windows_skip_taskbar = v;
        }
        if let Some(v) = patch.windows_undecorated_shadow {
            guard.windows_undecorated_shadow = v;
        }
        if let Some(v) = patch.linux_prefer_x11 {
            guard.linux_prefer_x11 = v;
        }
        if let Some(v) = patch.linux_respect_workarea {
            guard.linux_respect_workarea = v;
        }
        Self::save_to_path(&self.file_path, &guard);
        guard.clone()
    }

    pub fn reset_convenience_and_appearance_defaults(&self) -> AgentConfig {
        let mut guard = self.inner.lock().expect("config mutex poisoned");
        let defs = AgentConfig::default();
        guard.show_kero = defs.show_kero;
        guard.always_on_top = defs.always_on_top;
        guard.live2d_motion = defs.live2d_motion;
        guard.hourly_chime = defs.hourly_chime;
        guard.morning_briefing_enabled = defs.morning_briefing_enabled;
        guard.morning_briefing_hour = defs.morning_briefing_hour;
        guard.ambient_sound_preset = defs.ambient_sound_preset;
        guard.ambient_sound_volume = defs.ambient_sound_volume;
        guard.ambient_sync_pomodoro = defs.ambient_sync_pomodoro;
        guard.wellness_enabled = defs.wellness_enabled;
        guard.wellness_interval_min = defs.wellness_interval_min;
        guard.voice_speed = defs.voice_speed;
        guard.voice_intonation = defs.voice_intonation;
        guard.skin_opacity = defs.skin_opacity;
        guard.balloon_opacity = defs.balloon_opacity;
        guard.character_scale = defs.character_scale;
        guard.auto_talk_interval_sec = defs.auto_talk_interval_sec;
        guard.interest_news_weight = defs.interest_news_weight;
        guard.opaque_on_hover = defs.opaque_on_hover;
        guard.eye_tracking = defs.eye_tracking;
        guard.lock_position = defs.lock_position;
        guard.snap_to_bottom = defs.snap_to_bottom;
        guard.click_through_mode = defs.click_through_mode;
        guard.ui_language = defs.ui_language;
        guard.quiet_mode = defs.quiet_mode;
        guard.auto_hide_on_fullscreen = defs.auto_hide_on_fullscreen;
        guard.power_save_mode = defs.power_save_mode;
        guard.low_battery_alert = defs.low_battery_alert;
        guard.pomodoro_preset_idx = defs.pomodoro_preset_idx;
        guard.macos_accept_first_mouse = defs.macos_accept_first_mouse;
        guard.macos_window_shadow = defs.macos_window_shadow;
        guard.macos_show_in_dock = defs.macos_show_in_dock;
        guard.windows_skip_taskbar = defs.windows_skip_taskbar;
        guard.windows_undecorated_shadow = defs.windows_undecorated_shadow;
        guard.linux_prefer_x11 = defs.linux_prefer_x11;
        guard.linux_respect_workarea = defs.linux_respect_workarea;
        Self::save_to_path(&self.file_path, &guard);
        guard.clone()
    }

    /// Resets ONLY the settings belonging to the specified Settings Panel tab (0=Appearance, 1=OS/Accessories, 2=Voice, 3=AI).
    pub fn reset_tab_to_defaults(&self, tab_idx: usize) -> AgentConfig {
        let mut guard = self.inner.lock().expect("config mutex poisoned");
        let defs = AgentConfig::default();
        match tab_idx {
            0 => {
                guard.skin_opacity = defs.skin_opacity;
                guard.balloon_opacity = defs.balloon_opacity;
                guard.character_scale = defs.character_scale;
                guard.opaque_on_hover = defs.opaque_on_hover;
                guard.live2d_motion = defs.live2d_motion;
                guard.eye_tracking = defs.eye_tracking;
                guard.show_kero = defs.show_kero;
                guard.active_shell_id = defs.active_shell_id;
                guard.active_balloon_id = defs.active_balloon_id;
            }
            1 => {
                guard.ui_language = defs.ui_language;
                guard.always_on_top = defs.always_on_top;
                guard.click_through_mode = defs.click_through_mode;
                guard.lock_position = defs.lock_position;
                guard.snap_to_bottom = defs.snap_to_bottom;
                guard.hourly_chime = defs.hourly_chime;
                guard.quiet_mode = defs.quiet_mode;
                guard.auto_hide_on_fullscreen = defs.auto_hide_on_fullscreen;
                guard.pomodoro_preset_idx = defs.pomodoro_preset_idx;
                guard.auto_start_at_login = defs.auto_start_at_login;
                guard.power_save_mode = defs.power_save_mode;
                guard.low_battery_alert = defs.low_battery_alert;
                guard.morning_briefing_enabled = defs.morning_briefing_enabled;
                guard.morning_briefing_hour = defs.morning_briefing_hour;
                guard.ambient_sound_preset = defs.ambient_sound_preset;
                guard.ambient_sound_volume = defs.ambient_sound_volume;
                guard.ambient_sync_pomodoro = defs.ambient_sync_pomodoro;
                guard.wellness_enabled = defs.wellness_enabled;
                guard.wellness_interval_min = defs.wellness_interval_min;
                guard.calendar_enabled = defs.calendar_enabled;
                guard.calendar_use_os_native = defs.calendar_use_os_native;
                guard.calendar_briefing_interval_mins = defs.calendar_briefing_interval_mins;
                guard.calendar_default_travel_mins = defs.calendar_default_travel_mins;
                guard.macos_accept_first_mouse = defs.macos_accept_first_mouse;
                guard.macos_window_shadow = defs.macos_window_shadow;
                guard.macos_show_in_dock = defs.macos_show_in_dock;
                guard.windows_skip_taskbar = defs.windows_skip_taskbar;
                guard.windows_undecorated_shadow = defs.windows_undecorated_shadow;
                guard.linux_prefer_x11 = defs.linux_prefer_x11;
                guard.linux_respect_workarea = defs.linux_respect_workarea;
            }
            2 => {
                guard.voice_tts = defs.voice_tts;
                guard.tts_engine = defs.tts_engine;
                guard.kindle_tts_engine = defs.kindle_tts_engine;
                guard.voice_speed = defs.voice_speed;
                guard.voice_intonation = defs.voice_intonation;
            }
            3 => {
                guard.provider = defs.provider;
                guard.model = defs.model;
                guard.router_model = defs.router_model;
                guard.coding_model = defs.coding_model;
                guard.reasoning_model = defs.reasoning_model;
                guard.cloud_fallback = defs.cloud_fallback;
                guard.enable_tools = defs.enable_tools;
                guard.enable_clipboard_tool = defs.enable_clipboard_tool;
                guard.auto_talk_interval_sec = defs.auto_talk_interval_sec;
                guard.interest_news_weight = defs.interest_news_weight;
            }
            _ => {}
        }
        Self::save_to_path(&self.file_path, &guard);
        guard.clone()
    }

    pub fn active_memories(&self) -> Vec<MemoryItem> {
        let guard = self.inner.lock().expect("config mutex poisoned");
        Self::memories_slice(&guard, &guard.active_shell_id).to_vec()
    }

    pub fn memories_for_shell(&self, shell_id: &str) -> Vec<MemoryItem> {
        let guard = self.inner.lock().expect("config mutex poisoned");
        Self::memories_slice(&guard, shell_id).to_vec()
    }

    fn memories_slice<'a>(cfg: &'a AgentConfig, shell_id: &str) -> &'a [MemoryItem] {
        cfg.ghost_profiles
            .get(shell_id)
            .map(|p| p.memories.as_slice())
            .unwrap_or(&[])
    }

    fn resolve_shell_key(cfg: &AgentConfig, shell_id: Option<&str>) -> String {
        let raw = shell_id.unwrap_or(&cfg.active_shell_id).trim();
        if raw.is_empty() {
            default_shell_id()
        } else {
            raw.to_string()
        }
    }

    pub fn active_interests(&self) -> Vec<String> {
        let guard = self.inner.lock().expect("config mutex poisoned");
        let shell_id = Self::resolve_shell_key(&guard, None);
        guard
            .ghost_profiles
            .get(&shell_id)
            .map(|p| p.interests.clone())
            .unwrap_or_default()
    }

    pub fn interests_for_shell(&self, shell_id: &str) -> Vec<String> {
        let guard = self.inner.lock().expect("config mutex poisoned");
        let key = Self::resolve_shell_key(&guard, Some(shell_id));
        guard
            .ghost_profiles
            .get(&key)
            .map(|p| p.interests.clone())
            .unwrap_or_default()
    }

    pub fn add_interests(&self, topics: &[String]) -> Vec<String> {
        let active = self.get().active_shell_id;
        self.add_interests_for_shell(&active, topics)
    }

    pub fn add_interests_for_shell(&self, shell_id: &str, topics: &[String]) -> Vec<String> {
        let mut guard = self.inner.lock().expect("config mutex poisoned");
        let key = Self::resolve_shell_key(&guard, Some(shell_id));
        let mut changed = false;
        let snapshot = {
            let profile = guard.ghost_profiles.entry(key).or_default();
            for raw in topics {
                if let Some(clean) = sanitize_interest_topic(raw) {
                    profile
                        .interests
                        .retain(|existing| !existing.eq_ignore_ascii_case(&clean));
                    profile.interests.push(clean);
                    changed = true;
                }
            }
            if profile.interests.len() > MAX_INTEREST_TOPICS {
                let drop_n = profile.interests.len() - MAX_INTEREST_TOPICS;
                profile.interests.drain(0..drop_n);
                changed = true;
            }
            profile.interests.clone()
        };
        if changed {
            Self::save_to_path(&self.file_path, &guard);
        }
        snapshot
    }

    pub fn set_interests(&self, topics: &[String]) -> Vec<String> {
        let mut guard = self.inner.lock().expect("config mutex poisoned");
        let key = Self::resolve_shell_key(&guard, None);
        let cleaned = sanitize_and_dedup_interests(topics);
        let profile = guard.ghost_profiles.entry(key).or_default();
        profile.interests = cleaned.clone();
        Self::save_to_path(&self.file_path, &guard);
        cleaned
    }

    pub fn remove_interest(&self, topic: &str) -> Vec<String> {
        let active = self.get().active_shell_id;
        self.remove_interest_for_shell(&active, topic)
    }

    pub fn remove_interest_for_shell(&self, shell_id: &str, topic: &str) -> Vec<String> {
        let target = topic.trim();
        let mut guard = self.inner.lock().expect("config mutex poisoned");
        let key = Self::resolve_shell_key(&guard, Some(shell_id));
        let mut changed = false;
        let out = if let Some(profile) = guard.ghost_profiles.get_mut(&key) {
            let before = profile.interests.len();
            profile
                .interests
                .retain(|existing| !existing.eq_ignore_ascii_case(target));
            changed = profile.interests.len() != before;
            profile.interests.clone()
        } else {
            Vec::new()
        };
        if changed {
            Self::save_to_path(&self.file_path, &guard);
        }
        out
    }

    pub fn clear_interests(&self) -> Vec<String> {
        let active = self.get().active_shell_id;
        let _ = self.clear_interests_for_shell(&active);
        Vec::new()
    }

    pub fn clear_interests_for_shell(&self, shell_id: &str) -> usize {
        let mut guard = self.inner.lock().expect("config mutex poisoned");
        let key = Self::resolve_shell_key(&guard, Some(shell_id));
        if let Some(profile) = guard.ghost_profiles.get_mut(&key) {
            let removed = profile.interests.len();
            if removed > 0 {
                profile.interests.clear();
                Self::save_to_path(&self.file_path, &guard);
            }
            removed
        } else {
            0
        }
    }

    pub fn persona_override_for_shell(&self, shell_id: &str) -> Option<String> {
        let guard = self.inner.lock().ok()?;
        let custom = guard
            .ghost_profiles
            .get(shell_id)
            .map(|p| p.system_persona.trim())
            .unwrap_or("");
        if custom.is_empty() {
            None
        } else {
            Some(custom.to_string())
        }
    }

    pub fn set_persona_override_for_shell(&self, shell_id: &str, persona: &str) {
        let mut guard = self.inner.lock().expect("config mutex poisoned");
        let profile = guard
            .ghost_profiles
            .entry(shell_id.to_string())
            .or_default();
        profile.system_persona = persona.trim().to_string();
        Self::save_to_path(&self.file_path, &guard);
    }

    pub fn get_active_binds(&self, shell_id: &str, default_binds: &[i32]) -> Vec<i32> {
        let guard = self.inner.lock().expect("config mutex poisoned");
        if let Some(Some(saved)) = guard
            .ghost_profiles
            .get(shell_id)
            .map(|p| &p.active_binds)
        {
            return saved.clone();
        }
        let mut out = default_binds.to_vec();
        out.sort_unstable();
        out.dedup();
        out
    }

    pub fn toggle_shell_bind(
        &self,
        shell_id: &str,
        bind_id: i32,
        default_binds: &[i32],
    ) -> (Vec<i32>, bool) {
        let mut guard = self.inner.lock().expect("config mutex poisoned");
        let profile = guard
            .ghost_profiles
            .entry(shell_id.to_string())
            .or_default();
        let mut current = match &profile.active_binds {
            Some(list) => list.clone(),
            None => default_binds.to_vec(),
        };
        let now_enabled = if let Some(pos) = current.iter().position(|&id| id == bind_id) {
            current.remove(pos);
            false
        } else {
            current.push(bind_id);
            current.sort_unstable();
            current.dedup();
            true
        };
        profile.active_binds = Some(current.clone());
        Self::save_to_path(&self.file_path, &guard);
        (current, now_enabled)
    }

    pub fn get_shell_voice_speakers(&self, shell_id: &str) -> (Option<i64>, Option<i64>) {
        let guard = self.inner.lock().expect("config mutex poisoned");
        guard
            .ghost_profiles
            .get(shell_id)
            .map(|p| (p.sakura_speaker_id, p.kero_speaker_id))
            .unwrap_or((None, None))
    }

    pub fn get_shell_voice_profile(
        &self,
        shell_id: &str,
    ) -> (Option<i64>, Option<i64>, Option<String>) {
        let guard = self.inner.lock().expect("config mutex poisoned");
        guard
            .ghost_profiles
            .get(shell_id)
            .map(|p| {
                (
                    p.sakura_speaker_id,
                    p.kero_speaker_id,
                    p.kero_voice_archetype.clone(),
                )
            })
            .unwrap_or((None, None, None))
    }

    pub fn set_shell_kero_archetype(&self, shell_id: &str, archetype: Option<String>) {
        let mut guard = self.inner.lock().expect("config mutex poisoned");
        let profile = guard
            .ghost_profiles
            .entry(shell_id.to_string())
            .or_default();
        profile.kero_voice_archetype = archetype
            .as_deref()
            .and_then(normalize_kero_archetype_str);
        Self::save_to_path(&self.file_path, &guard);
    }

    pub fn set_shell_voice_speaker(
        &self,
        shell_id: &str,
        scope: u8,
        speaker_id: Option<i64>,
    ) {
        let mut guard = self.inner.lock().expect("config mutex poisoned");
        let profile = guard
            .ghost_profiles
            .entry(shell_id.to_string())
            .or_default();
        if scope == 1 {
            profile.kero_speaker_id = speaker_id;
        } else {
            profile.sakura_speaker_id = speaker_id;
        }
        Self::save_to_path(&self.file_path, &guard);
    }

    pub fn add_reminder(
        &self,
        message: &str,
        fire_at_unix: i64,
        shell_id: Option<&str>,
    ) -> ReminderItem {
        let mut guard = self.inner.lock().expect("config mutex poisoned");
        let target_shell = shell_id
            .map(|s| s.to_string())
            .unwrap_or_else(|| guard.active_shell_id.clone());
        let id = format!(
            "rem_{}_{}",
            Utc::now().timestamp_millis(),
            guard.reminders.len() + 1
        );
        let item = ReminderItem {
            id,
            message: message.trim().chars().take(240).collect(),
            fire_at_unix,
            shell_id: target_shell,
            done: false,
        };
        guard.reminders.push(item.clone());
        // Retain at most 64 recent reminders to keep config.json lean.
        if guard.reminders.len() > 64 {
            let drain_count = guard.reminders.len() - 64;
            guard.reminders.drain(0..drain_count);
        }
        Self::save_to_path(&self.file_path, &guard);
        item
    }

    pub fn list_reminders(&self, include_done: bool) -> Vec<ReminderItem> {
        let guard = self.inner.lock().expect("config mutex poisoned");
        guard
            .reminders
            .iter()
            .filter(|r| include_done || !r.done)
            .cloned()
            .collect()
    }

    pub fn take_due_reminders(&self, now_unix: i64) -> Vec<ReminderItem> {
        let mut guard = self.inner.lock().expect("config mutex poisoned");
        let mut due = Vec::new();
        let mut changed = false;
        for rem in &mut guard.reminders {
            if !rem.done && rem.fire_at_unix <= now_unix {
                rem.done = true;
                due.push(rem.clone());
                changed = true;
            }
        }
        if changed {
            Self::save_to_path(&self.file_path, &guard);
        }
        due
    }

    pub fn upsert_memory(&self, title: &str, content: &str) -> MemoryItem {
        let active = self.get().active_shell_id;
        self.upsert_memory_for_shell(&active, title, content)
    }

    pub fn upsert_memory_for_shell(
        &self,
        shell_id: &str,
        title: &str,
        content: &str,
    ) -> MemoryItem {
        let clean_title: String = title.trim().chars().take(120).collect();
        let clean_title = if clean_title.is_empty() {
            "note".to_string()
        } else {
            clean_title
        };
        let clean_content: String = content.trim().chars().take(4000).collect();
        let entry = MemoryItem {
            title: clean_title.clone(),
            content: clean_content,
            updated_at: Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        };
        let mut guard = self.inner.lock().expect("config mutex poisoned");
        let profile = guard
            .ghost_profiles
            .entry(shell_id.to_string())
            .or_default();
        if let Some(existing) = profile
            .memories
            .iter_mut()
            .find(|m| m.title.eq_ignore_ascii_case(&clean_title))
        {
            *existing = entry.clone();
        } else {
            profile.memories.push(entry.clone());
            if profile.memories.len() > MAX_MEMORIES_PER_SHELL {
                let drop_n = profile.memories.len() - MAX_MEMORIES_PER_SHELL;
                profile.memories.drain(0..drop_n);
            }
        }
        Self::save_to_path(&self.file_path, &guard);
        entry
    }

    pub fn list_memories(&self) -> Vec<MemoryItem> {
        let active = self.get().active_shell_id;
        self.list_memories_for_shell(&active)
    }

    pub fn list_memories_for_shell(&self, shell_id: &str) -> Vec<MemoryItem> {
        let guard = self.inner.lock().expect("config mutex poisoned");
        Self::memories_slice(&guard, shell_id).to_vec()
    }

    pub fn delete_memory(&self, title: &str) -> bool {
        let active = self.get().active_shell_id;
        self.delete_memory_for_shell(&active, title)
    }

    pub fn delete_memory_for_shell(&self, shell_id: &str, title: &str) -> bool {
        let target = title.trim();
        if target.is_empty() {
            return false;
        }
        let mut guard = self.inner.lock().expect("config mutex poisoned");
        let key = Self::resolve_shell_key(&guard, Some(shell_id));
        let mut removed = false;
        if let Some(profile) = guard.ghost_profiles.get_mut(&key) {
            let before = profile.memories.len();
            profile
                .memories
                .retain(|m| !m.title.eq_ignore_ascii_case(target));
            removed = profile.memories.len() != before;
        }
        if removed {
            Self::save_to_path(&self.file_path, &guard);
        }
        removed
    }

    pub fn clear_memories(&self) -> usize {
        let active = self.get().active_shell_id;
        self.clear_memories_for_shell(&active)
    }

    pub fn clear_memories_for_shell(&self, shell_id: &str) -> usize {
        let mut guard = self.inner.lock().expect("config mutex poisoned");
        let key = Self::resolve_shell_key(&guard, Some(shell_id));
        if let Some(profile) = guard.ghost_profiles.get_mut(&key) {
            let removed = profile.memories.len();
            if removed > 0 {
                profile.memories.clear();
                Self::save_to_path(&self.file_path, &guard);
            }
            removed
        } else {
            0
        }
    }

    pub fn search_memories(&self, keyword: &str) -> Vec<MemoryItem> {
        let active = self.get().active_shell_id;
        self.search_memories_for_shell(&active, keyword)
    }

    pub fn search_memories_for_shell(&self, shell_id: &str, keyword: &str) -> Vec<MemoryItem> {
        let q = keyword.trim().to_lowercase();
        let guard = self.inner.lock().expect("config mutex poisoned");
        let mems = Self::memories_slice(&guard, shell_id);
        if q.is_empty() {
            let start = mems.len().saturating_sub(10);
            return mems[start..].to_vec();
        }
        mems.iter()
            .filter(|m| m.title.to_lowercase().contains(&q) || m.content.to_lowercase().contains(&q))
            .cloned()
            .collect()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsDiffCounts {
    pub appearance: usize,
    pub os: usize,
    pub voice: usize,
    pub ai: usize,
    pub total: usize,
}

impl SettingsDiffCounts {
    pub fn for_tab(self, tab_idx: usize) -> usize {
        match tab_idx {
            0 => self.appearance,
            1 => self.os,
            2 => self.voice,
            3 => self.ai,
            _ => 0,
        }
    }
}

pub fn parse_settings_tab_id(raw: &str) -> Option<usize> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "0" | "appearance" | "display" | "skin" | "외형" | "外観" => Some(0),
        "1" | "os" | "behavior" | "accessories" | "동작" | "動作" => Some(1),
        "2" | "voice" | "tts" | "audio" | "음성" | "音声" => Some(2),
        "3" | "ai" | "llm" | "model" | "chat" => Some(3),
        _ => None,
    }
}

/// Returns a cached singleton reference to `AgentConfig::default()`, avoiding repeated
/// heap allocations (`String`/`Vec`) during per-frame settings diff checks.
pub fn default_agent_config() -> &'static AgentConfig {
    static DEFAULT_CFG: OnceLock<AgentConfig> = OnceLock::new();
    DEFAULT_CFG.get_or_init(AgentConfig::default)
}

/// Computes per-tab count of user settings that currently differ from `AgentConfig::default()`.
pub fn compute_settings_diff_counts(cfg: &AgentConfig) -> SettingsDiffCounts {
    let d = default_agent_config();
    let fdiff = |a: f32, b: f32| (a - b).abs() > 0.005;
    let appearance = [
        fdiff(cfg.skin_opacity, d.skin_opacity),
        fdiff(cfg.balloon_opacity, d.balloon_opacity),
        fdiff(cfg.character_scale, d.character_scale),
        cfg.opaque_on_hover != d.opaque_on_hover,
        cfg.live2d_motion != d.live2d_motion,
        cfg.eye_tracking != d.eye_tracking,
        cfg.show_kero != d.show_kero,
        cfg.active_shell_id != d.active_shell_id,
        cfg.active_balloon_id != d.active_balloon_id,
    ]
    .into_iter()
    .filter(|&b| b)
    .count();

    let os = [
        cfg.ui_language != d.ui_language,
        cfg.always_on_top != d.always_on_top,
        cfg.click_through_mode != d.click_through_mode,
        cfg.lock_position != d.lock_position,
        cfg.snap_to_bottom != d.snap_to_bottom,
        cfg.hourly_chime != d.hourly_chime,
        cfg.quiet_mode != d.quiet_mode,
        cfg.auto_hide_on_fullscreen != d.auto_hide_on_fullscreen,
        cfg.pomodoro_preset_idx != d.pomodoro_preset_idx,
        cfg.auto_start_at_login != d.auto_start_at_login,
        cfg.power_save_mode != d.power_save_mode,
        cfg.low_battery_alert != d.low_battery_alert,
        cfg.morning_briefing_enabled != d.morning_briefing_enabled,
        cfg.morning_briefing_hour != d.morning_briefing_hour,
        cfg.ambient_sound_preset != d.ambient_sound_preset,
        fdiff(cfg.ambient_sound_volume, d.ambient_sound_volume),
        cfg.ambient_sync_pomodoro != d.ambient_sync_pomodoro,
        cfg.wellness_enabled != d.wellness_enabled,
        cfg.wellness_interval_min != d.wellness_interval_min,
        cfg.calendar_enabled != d.calendar_enabled,
        cfg.calendar_use_os_native != d.calendar_use_os_native,
        cfg.calendar_briefing_interval_mins != d.calendar_briefing_interval_mins,
        cfg.calendar_default_travel_mins != d.calendar_default_travel_mins,
        cfg.macos_accept_first_mouse != d.macos_accept_first_mouse,
        cfg.macos_window_shadow != d.macos_window_shadow,
        cfg.macos_show_in_dock != d.macos_show_in_dock,
        cfg.windows_skip_taskbar != d.windows_skip_taskbar,
        cfg.windows_undecorated_shadow != d.windows_undecorated_shadow,
        cfg.linux_prefer_x11 != d.linux_prefer_x11,
        cfg.linux_respect_workarea != d.linux_respect_workarea,
    ]
    .into_iter()
    .filter(|&b| b)
    .count();

    let voice = [
        cfg.voice_tts != d.voice_tts,
        cfg.tts_engine != d.tts_engine,
        cfg.kindle_tts_engine != d.kindle_tts_engine,
        fdiff(cfg.voice_speed, d.voice_speed),
        fdiff(cfg.voice_intonation, d.voice_intonation),
    ]
    .into_iter()
    .filter(|&b| b)
    .count();

    let ai = [
        cfg.provider != d.provider,
        cfg.model != d.model,
        cfg.router_model != d.router_model,
        cfg.coding_model != d.coding_model,
        cfg.reasoning_model != d.reasoning_model,
        cfg.cloud_fallback != d.cloud_fallback,
        cfg.enable_tools != d.enable_tools,
        cfg.enable_clipboard_tool != d.enable_clipboard_tool,
        cfg.auto_talk_interval_sec != d.auto_talk_interval_sec,
        fdiff(cfg.interest_news_weight, d.interest_news_weight),
    ]
    .into_iter()
    .filter(|&b| b)
    .count();

    SettingsDiffCounts {
        appearance,
        os,
        voice,
        ai,
        total: appearance + os + voice + ai,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_and_memory() {
        let dir = std::env::temp_dir().join(format!("nanikaai_cfg_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = ConfigStore::new(Some(dir.clone()));
        store.update(ConfigPatch {
            provider: Some("linux-ollama".to_string()),
            model: Some("gemma4:latest".to_string()),
            ..Default::default()
        });
        let saved = store.upsert_memory("Tea", "Earl Grey hot");
        assert_eq!(saved.title, "Tea");

        let reloaded = ConfigStore::new(Some(dir.clone()));
        let cfg = reloaded.get();
        assert_eq!(cfg.provider, "linux-ollama");
        assert_eq!(cfg.remote_endpoint_url, "http://127.0.0.1:21435");
        assert_eq!(reloaded.search_memories("grey").len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_clamping_reset_and_legacy_migration() {
        assert!((clamp_skin_opacity(0.02) - 0.15).abs() < 1e-4);
        assert!((clamp_balloon_opacity(0.05) - 0.25).abs() < 1e-4);
        assert!((clamp_character_scale(2.5) - 1.50).abs() < 1e-4);

        let root = std::env::temp_dir().join(format!("nanikaai_mig_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let leg = root.join("legacy");
        let target = root.join(".nanikaai");
        fs::create_dir_all(&leg).unwrap();
        fs::write(
            leg.join("config.json"),
            r#"{"provider":"openai","model":"gpt-4o","api_key":"secret-keep","skin_opacity":0.68}"#,
        )
        .unwrap();

        let store = ConfigStore::new_with_migration(target.clone(), std::slice::from_ref(&leg));
        assert!(target.join("config.json").is_file());
        let cfg = store.get();
        assert_eq!(cfg.provider, "openai");
        assert_eq!(cfg.api_key, "secret-keep");
        assert!((cfg.skin_opacity - 0.68).abs() < 1e-3);

        store.update(ConfigPatch {
            lock_position: Some(true),
            click_through_mode: Some(true),
            character_scale: Some(1.25),
            auto_talk_interval_sec: Some(30),
            interest_news_weight: Some(0.80),
            ..Default::default()
        });
        let saved_interests = store.add_interests(&["Rust".to_string(), "AIエージェント".to_string()]);
        assert_eq!(saved_interests.len(), 2);

        let reset = store.reset_convenience_and_appearance_defaults();
        assert!(!reset.lock_position);
        assert!(!reset.click_through_mode);
        assert!((reset.skin_opacity - 1.0).abs() < 1e-4);
        assert!((reset.character_scale - 1.0).abs() < 1e-4);
        assert_eq!(reset.auto_talk_interval_sec, 180);
        assert!((reset.interest_news_weight - 0.50).abs() < 1e-4);
        assert_eq!(store.active_interests(), vec!["Rust", "AIエージェント"]);
        // Preserves AI credentials & provider
        assert_eq!(reset.provider, "openai");
        assert_eq!(reset.api_key, "secret-keep");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn autotalk_interval_weight_clamping_and_interest_storage() {
        assert_eq!(clamp_auto_talk_interval_sec(0), 0);
        assert_eq!(clamp_auto_talk_interval_sec(10), 30);
        assert_eq!(clamp_auto_talk_interval_sec(30), 30);
        assert_eq!(clamp_auto_talk_interval_sec(9999), 1800);

        assert!((clamp_interest_news_weight(-0.2) - 0.0).abs() < 1e-4);
        assert!((clamp_interest_news_weight(0.47) - 0.45).abs() < 1e-4);
        assert!((clamp_interest_news_weight(0.95) - 0.80).abs() < 1e-4);
        assert!((clamp_interest_news_weight(f32::NAN) - 0.50).abs() < 1e-4);

        assert_eq!(sanitize_interest_topic("  반도체  뉴스?! ").as_deref(), Some("반도체 뉴스"));
        assert_eq!(sanitize_interest_topic("猫").as_deref(), Some("猫"));
        assert_eq!(sanitize_interest_topic("a"), None);
        assert_eq!(sanitize_interest_topic("관심사"), None);
        assert_eq!(sanitize_interest_topic("https://example.com"), None);
        assert_eq!(sanitize_interest_topic("/etc/passwd"), None);

        let dir = std::env::temp_dir().join(format!("nanikaai_int_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = ConfigStore::new(Some(dir.clone()));
        store.add_interests(&["宇宙開発".to_string(), "Rust".to_string()]);
        store.add_interests_for_shell("other_shell", &["料理".to_string()]);

        let reloaded = ConfigStore::new(Some(dir.clone()));
        assert_eq!(reloaded.active_interests(), vec!["宇宙開発", "Rust"]);
        assert_eq!(reloaded.interests_for_shell("other_shell"), vec!["料理"]);
        reloaded.remove_interest("rust");
        assert_eq!(reloaded.active_interests(), vec!["宇宙開発"]);
        reloaded.clear_interests();
        assert!(reloaded.active_interests().is_empty());
        assert_eq!(reloaded.interests_for_shell("other_shell"), vec!["料理"]);
        let _ = fs::remove_dir_all(&dir);
    }
}
