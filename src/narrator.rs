use crate::companion_extras::{
    edge_tts_short_name_for_id, ensure_tts_engine_ready_with_mode_blocking,
    fetch_voices_from_engine, is_blocked_drop_target, is_os_tts_style_id,
    resolve_os_tts_voice_by_id, synthesize_edge_tts_mp3_to_file, try_os_tts_blocking_with_voice,
    KeroVoiceArchetype, TtsVoiceOption,
};
use crate::dialogue_parser::{parse_dialogue, DialogueAction};
use crate::i18n::UiLang;
use regex::Regex;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use url::Url;

/// Maximum uncompressed text bytes read from an EPUB or text file (DoS / ZIP bomb guard).
const MAX_NARRATION_TEXT_BYTES: usize = 4 * 1024 * 1024;
/// Maximum utterances queued per narration session for responsive desktop playback.
const MAX_UTTERANCES_PER_SESSION: usize = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Emotion {
    Neutral,
    Happy,
    Sad,
    Angry,
    Fear,
    Surprise,
    Disgust,
}

impl Emotion {
    pub fn as_str(self) -> &'static str {
        match self {
            Emotion::Neutral => "Neutral",
            Emotion::Happy => "Happy",
            Emotion::Sad => "Sad",
            Emotion::Angry => "Angry",
            Emotion::Fear => "Fear",
            Emotion::Surprise => "Surprise",
            Emotion::Disgust => "Disgust",
        }
    }

    /// Map detected emotion to Sakura (\0) facial expression surface ID (0..=9).
    pub fn sakura_surface(self) -> i32 {
        match self {
            Emotion::Neutral => 0,
            Emotion::Happy => 5,
            Emotion::Sad => 4,
            Emotion::Angry => 7,
            Emotion::Fear => 6,
            Emotion::Surprise => 3,
            Emotion::Disgust => 1,
        }
    }

    pub fn label(self, lang: UiLang) -> &'static str {
        match (lang, self) {
            (UiLang::Ko, Emotion::Neutral) => "차분",
            (UiLang::Ko, Emotion::Happy) => "기쁨",
            (UiLang::Ko, Emotion::Sad) => "슬픔",
            (UiLang::Ko, Emotion::Angry) => "분노",
            (UiLang::Ko, Emotion::Fear) => "긴장",
            (UiLang::Ko, Emotion::Surprise) => "놀람",
            (UiLang::Ko, Emotion::Disgust) => "짜증",
            (UiLang::Ja, Emotion::Neutral) => "平常",
            (UiLang::Ja, Emotion::Happy) => "喜び",
            (UiLang::Ja, Emotion::Sad) => "悲しみ",
            (UiLang::Ja, Emotion::Angry) => "怒り",
            (UiLang::Ja, Emotion::Fear) => "緊張",
            (UiLang::Ja, Emotion::Surprise) => "驚き",
            (UiLang::Ja, Emotion::Disgust) => "不快",
            (UiLang::En, _) => self.as_str(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UtteranceKind {
    Heading,
    Narration,
    Dialogue,
    Monologue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NarratorPreset {
    Auto,
    Mai,
    Shino,
    Sayo,
    Airi,
}

impl NarratorPreset {
    pub fn parse(raw: Option<&str>) -> Self {
        match raw.unwrap_or("auto").trim().to_ascii_lowercase().as_str() {
            "mai" | "まい" => NarratorPreset::Mai,
            "shino" | "天深シノ" => NarratorPreset::Shino,
            "sayo" | "小夜" | "小夜/sayo" => NarratorPreset::Sayo,
            "airi" | "みちのくあいり" => NarratorPreset::Airi,
            _ => NarratorPreset::Auto,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            NarratorPreset::Auto => "auto",
            NarratorPreset::Mai => "mai",
            NarratorPreset::Shino => "shino",
            NarratorPreset::Sayo => "sayo",
            NarratorPreset::Airi => "airi",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Utterance {
    pub index: usize,
    pub episode: String,
    pub kind: UtteranceKind,
    pub text: String,
    pub emotion: Emotion,
    pub intensity: f32,
    pub pause_after_ms: u64,
    pub has_emphasis: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EmotionProsody {
    pub speed_scale: f64,
    pub pitch_scale: f64,
    pub intonation_scale: f64,
    pub volume_scale: f64,
    pub tempo_dynamics_scale: f64,
}

/// Maximum saved reading bookmarks persisted on disk.
pub const MAX_NARRATION_BOOKMARKS: usize = 50;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NarrationStatus {
    pub active: bool,
    #[serde(default)]
    pub paused: bool,
    pub title: String,
    pub source_kind: String,
    #[serde(default)]
    pub source_key: String,
    pub preset: String,
    pub speaker_name: String,
    pub current_index: usize,
    pub total_utterances: usize,
    pub current_emotion: String,
    pub current_text: String,
    pub last_error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NarrationBookmark {
    pub source_key: String,
    pub title: String,
    pub source_kind: String,
    /// Zero-based utterance index to resume from.
    pub utterance_index: usize,
    pub total_utterances: usize,
    #[serde(default)]
    pub snippet: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct NarrationDocument {
    pub title: String,
    pub source_kind: String,
    pub utterances: Vec<Utterance>,
}

static NARRATION_GEN: AtomicU64 = AtomicU64::new(1);
static NARRATION_STOP: AtomicBool = AtomicBool::new(false);
static NARRATION_PAUSED: AtomicBool = AtomicBool::new(false);
static NARRATION_SKIP_DELTA: AtomicI64 = AtomicI64::new(0);

fn interrupt_active_audio_child() {
    if let Ok(mut guard) = active_child_slot().lock() {
        if let Some(ref mut child) = *guard {
            let _ = child.kill();
            let _ = child.wait();
        }
        *guard = None;
    }
}

fn default_bookmarks_path() -> PathBuf {
    if let Ok(custom) = std::env::var("NANIKAAI_NARRATION_BOOKMARKS_PATH") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home)
        .join(".nanikaai")
        .join("narration_bookmarks.json")
}

/// Builds a stable, privacy-safe bookmark key for a file path or raw text title.
pub fn narration_source_key(path: Option<&Path>, title: &str) -> String {
    if let Some(p) = path {
        let canon = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let file_name = canon
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("document");
        let mut h: u64 = 0xcbf29ce484222325;
        for b in canon.to_string_lossy().as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        format!("file:{file_name}:{h:016x}")
    } else {
        let clean: String = title
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(64)
            .collect();
        let label = if clean.is_empty() { "Text" } else { &clean };
        format!("text:{label}")
    }
}

struct BookmarkStoreState {
    loaded_path: Option<PathBuf>,
    items: Vec<NarrationBookmark>,
}

impl BookmarkStoreState {
    fn ensure_loaded(&mut self) -> PathBuf {
        let target = default_bookmarks_path();
        if self.loaded_path.as_ref() != Some(&target) {
            self.items = load_bookmarks_from_path(&target);
            self.loaded_path = Some(target.clone());
        }
        target
    }
}

static BOOKMARK_STORE: OnceLock<Mutex<BookmarkStoreState>> = OnceLock::new();

fn bookmark_store() -> &'static Mutex<BookmarkStoreState> {
    BOOKMARK_STORE.get_or_init(|| {
        Mutex::new(BookmarkStoreState {
            loaded_path: None,
            items: Vec::new(),
        })
    })
}

pub fn load_bookmarks_from_path(path: &Path) -> Vec<NarrationBookmark> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<NarrationBookmark>>(&raw).unwrap_or_default()
}

pub fn save_bookmarks_to_path(
    path: &Path,
    items: &[NarrationBookmark],
) -> Result<bool, String> {
    let serialized = serde_json::to_string_pretty(items).map_err(|e| e.to_string())?;
    if let Ok(existing) = fs::read_to_string(path) {
        if existing == serialized {
            return Ok(false);
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serialized.as_bytes()).map_err(|e| e.to_string())?;
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(path);
        fs::rename(&tmp, path).map_err(|e| format!("{err}; retry failed: {e}"))?;
    }
    Ok(true)
}

pub fn list_narration_bookmarks() -> Vec<NarrationBookmark> {
    let mut guard = bookmark_store().lock().unwrap_or_else(|e| e.into_inner());
    let _ = guard.ensure_loaded();
    guard.items.clone()
}

pub fn get_narration_bookmark(source_key: &str) -> Option<NarrationBookmark> {
    let mut guard = bookmark_store().lock().unwrap_or_else(|e| e.into_inner());
    let _ = guard.ensure_loaded();
    guard
        .items
        .iter()
        .find(|b| b.source_key == source_key)
        .cloned()
}

pub fn save_narration_bookmark(bm: NarrationBookmark) {
    if bm.source_key.trim().is_empty() || bm.total_utterances == 0 {
        return;
    }
    let mut guard = bookmark_store().lock().unwrap_or_else(|e| e.into_inner());
    let path = guard.ensure_loaded();
    guard.items.retain(|b| b.source_key != bm.source_key);
    guard.items.insert(0, bm);
    guard.items.truncate(MAX_NARRATION_BOOKMARKS);
    let _ = save_bookmarks_to_path(&path, &guard.items);
}

pub fn remove_narration_bookmark(source_key: &str) -> bool {
    let mut guard = bookmark_store().lock().unwrap_or_else(|e| e.into_inner());
    let path = guard.ensure_loaded();
    let before = guard.items.len();
    guard.items.retain(|b| b.source_key != source_key);
    let removed = guard.items.len() != before;
    if removed {
        let _ = save_bookmarks_to_path(&path, &guard.items);
    }
    removed
}

pub fn clear_narration_bookmarks() {
    let mut guard = bookmark_store().lock().unwrap_or_else(|e| e.into_inner());
    let path = guard.ensure_loaded();
    guard.items.clear();
    let _ = save_bookmarks_to_path(&path, &guard.items);
}

/// Resolves the 0-based starting utterance index from explicit `start_index` or a saved bookmark.
pub fn resolve_start_index(
    total_utterances: usize,
    source_key: &str,
    explicit_start: Option<usize>,
    resume_bookmark: bool,
) -> usize {
    if total_utterances == 0 {
        return 0;
    }
    let max_idx = total_utterances - 1;
    if let Some(idx) = explicit_start {
        return idx.min(max_idx);
    }
    if resume_bookmark {
        if let Some(bm) = get_narration_bookmark(source_key) {
            return bm.utterance_index.min(max_idx);
        }
    }
    0
}

fn should_interrupt_utterance(my_gen: u64) -> bool {
    NARRATION_STOP.load(Ordering::SeqCst)
        || NARRATION_GEN.load(Ordering::SeqCst) != my_gen
        || NARRATION_PAUSED.load(Ordering::SeqCst)
        || NARRATION_SKIP_DELTA.load(Ordering::SeqCst) != 0
}

/// Pauses active emotional narration immediately and preserves the current sentence bookmark.
pub fn pause_narration() -> NarrationStatus {
    NARRATION_PAUSED.store(true, Ordering::SeqCst);
    interrupt_active_audio_child();
    if let Ok(mut st) = status_slot().lock() {
        if st.active {
            st.paused = true;
            if !st.source_key.is_empty() && st.total_utterances > 0 {
                let idx0 = st.current_index.saturating_sub(1);
                let bm = NarrationBookmark {
                    source_key: st.source_key.clone(),
                    title: st.title.clone(),
                    source_kind: st.source_kind.clone(),
                    utterance_index: idx0,
                    total_utterances: st.total_utterances,
                    snippet: st.current_text.chars().take(64).collect(),
                    updated_at: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
                };
                save_narration_bookmark(bm);
            }
        }
        return st.clone();
    }
    current_narration_status()
}

/// Resumes a paused emotional narration session from the interrupted sentence.
pub fn resume_narration() -> NarrationStatus {
    NARRATION_PAUSED.store(false, Ordering::SeqCst);
    if let Ok(mut st) = status_slot().lock() {
        st.paused = false;
        return st.clone();
    }
    current_narration_status()
}

/// Toggles pause/resume state on the active narration session.
pub fn toggle_pause_narration() -> NarrationStatus {
    if NARRATION_PAUSED.load(Ordering::SeqCst) {
        resume_narration()
    } else {
        pause_narration()
    }
}

/// Skips forward (`delta > 0`) or backward (`delta < 0`) by sentence(s) during active narration.
pub fn skip_narration(delta: isize) -> NarrationStatus {
    let clamped = (delta as i64).clamp(-50, 50);
    if clamped == 0 {
        return current_narration_status();
    }
    NARRATION_PAUSED.store(false, Ordering::SeqCst);
    NARRATION_SKIP_DELTA.fetch_add(clamped, Ordering::SeqCst);
    interrupt_active_audio_child();
    if let Ok(mut st) = status_slot().lock() {
        st.paused = false;
        if st.total_utterances > 0 {
            let cur0 = st.current_index.saturating_sub(1) as i64;
            let next0 = (cur0 + clamped).clamp(0, (st.total_utterances - 1) as i64) as usize;
            st.current_index = next0 + 1;
        }
        return st.clone();
    }
    current_narration_status()
}

fn active_child_slot() -> &'static Mutex<Option<Child>> {
    static SLOT: OnceLock<Mutex<Option<Child>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn status_slot() -> &'static Mutex<NarrationStatus> {
    static SLOT: OnceLock<Mutex<NarrationStatus>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(NarrationStatus::default()))
}

/// Snapshot current emotional narration state (for GUI menu & `GET /api/narrate`).
pub fn current_narration_status() -> NarrationStatus {
    status_slot()
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default()
}

/// Returns true if an emotional narration session is currently playing.
pub fn is_narration_active() -> bool {
    status_slot().lock().map(|s| s.active).unwrap_or(false)
}

/// Immediately stop any active narration session and terminate the active audio player child.
pub fn stop_narration() -> bool {
    let was_active = is_narration_active();
    NARRATION_GEN.fetch_add(1, Ordering::SeqCst);
    NARRATION_STOP.store(true, Ordering::SeqCst);
    NARRATION_PAUSED.store(false, Ordering::SeqCst);
    NARRATION_SKIP_DELTA.store(0, Ordering::SeqCst);
    interrupt_active_audio_child();
    if let Ok(mut st) = status_slot().lock() {
        st.active = false;
        st.paused = false;
    }
    was_active
}

/// Returns true if the given file extension is supported for direct emotional narration.
pub fn is_narratable_extension(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(ext.as_str(), "epub" | "txt" | "md" | "markdown")
}

fn decode_html_entities(input: &str) -> String {
    let mut out = input
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&#x3000;", " ")
        .replace("&#12288;", " ");
    static NUM_RE: OnceLock<Regex> = OnceLock::new();
    let num_re = NUM_RE.get_or_init(|| Regex::new(r"&#(x[0-9a-fA-F]+|[0-9]+);").unwrap());
    out = num_re
        .replace_all(&out, |caps: &regex::Captures| {
            let raw = &caps[1];
            let code = if let Some(hex) = raw.strip_prefix('x').or_else(|| raw.strip_prefix('X')) {
                u32::from_str_radix(hex, 16).ok()
            } else {
                raw.parse::<u32>().ok()
            };
            code.and_then(char::from_u32)
                .map(|c| c.to_string())
                .unwrap_or_default()
        })
        .into_owned();
    out
}

/// Normalize EPUB3 `<ruby>` and bouten emphasis tags for natural TTS reading.
/// Returns `(cleaned_plain_text, has_emphasis)`.
pub fn normalize_xhtml_block_for_tts(html: &str) -> (String, bool) {
    let mut has_emphasis = html.contains("bouten");
    static RP_RE: OnceLock<Regex> = OnceLock::new();
    static RUBY_RE: OnceLock<Regex> = OnceLock::new();
    static RT_RE: OnceLock<Regex> = OnceLock::new();
    static TAG_RE: OnceLock<Regex> = OnceLock::new();
    let rp_re = RP_RE.get_or_init(|| Regex::new(r"(?is)<rp\b[^>]*>.*?</rp>").unwrap());
    let ruby_re = RUBY_RE.get_or_init(|| Regex::new(r"(?is)<ruby\b([^>]*)>(.*?)</ruby>").unwrap());
    let rt_re = RT_RE.get_or_init(|| Regex::new(r"(?is)<rt\b[^>]*>(.*?)</rt>").unwrap());
    let tag_re = TAG_RE.get_or_init(|| Regex::new(r"(?is)<[^>]+>").unwrap());

    let no_rp = rp_re.replace_all(html, "");
    let replaced_ruby = ruby_re.replace_all(&no_rp, |caps: &regex::Captures| {
        let attrs = &caps[1];
        let inner = &caps[2];
        let mut rt_parts = Vec::new();
        for rt_cap in rt_re.captures_iter(inner) {
            let rt_plain = tag_re.replace_all(&rt_cap[1], "");
            rt_parts.push(rt_plain.trim().to_string());
        }
        let rt_joined = rt_parts.join("");
        let is_bouten = attrs.contains("bouten")
            || (!rt_joined.is_empty()
                && rt_joined
                    .chars()
                    .all(|ch| matches!(ch, '﹅' | '・' | '●' | '◦' | '丶' | '、' | '。')));
        let base_only = rt_re.replace_all(inner, "");
        let base_plain = tag_re.replace_all(&base_only, "").into_owned();
        if is_bouten {
            has_emphasis = true;
            base_plain
        } else if !rt_joined.is_empty() {
            rt_joined
        } else {
            base_plain
        }
    });

    let stripped = tag_re.replace_all(&replaced_ruby, "");
    let decoded = decode_html_entities(&stripped);
    (clean_text_for_tts(&decoded), has_emphasis)
}

/// Clean decorative lines, kaomoji, brackets, and excess ellipses for smooth TTS synthesis.
pub fn clean_text_for_tts(raw: &str) -> String {
    let trimmed = raw.replace('\u{3000}', " ").trim().to_string();
    if trimmed.is_empty() {
        return String::new();
    }
    static KAOMOJI_RE: OnceLock<Regex> = OnceLock::new();
    static DECO_RE: OnceLock<Regex> = OnceLock::new();
    static B1_RE: OnceLock<Regex> = OnceLock::new();
    static B2_RE: OnceLock<Regex> = OnceLock::new();
    static B3_RE: OnceLock<Regex> = OnceLock::new();
    static DASH_RE: OnceLock<Regex> = OnceLock::new();
    static ELL_RE: OnceLock<Regex> = OnceLock::new();
    static DOT_RE: OnceLock<Regex> = OnceLock::new();
    static WS_RE: OnceLock<Regex> = OnceLock::new();
    let kaomoji_re = KAOMOJI_RE
        .get_or_init(|| Regex::new(r"[（(]\s*[\^;；・ω｀´\-_~*°∀▽Д]+\s*[)）]").unwrap());
    let deco_re = DECO_RE.get_or_init(|| {
        Regex::new(r"^[＊*◆◇■□●○★☆▲△▼▽\-_=＝~～・─―—\s]+$").unwrap()
    });
    let s = kaomoji_re.replace_all(&trimmed, "").trim().to_string();
    if s.is_empty() || deco_re.is_match(&s) {
        return String::new();
    }
    let b1 = B1_RE.get_or_init(|| Regex::new(r"【([^】]+)】(\S)").unwrap());
    let s = b1.replace_all(&s, "$1、$2");
    let b2 = B2_RE.get_or_init(|| Regex::new(r"【([^】]+)】").unwrap());
    let s = b2.replace_all(&s, "$1");
    let b3 = B3_RE.get_or_init(|| Regex::new(r"〈([^〉]+)〉").unwrap());
    let s = b3.replace_all(&s, "$1");
    let dash_re = DASH_RE.get_or_init(|| Regex::new(r"[―—─]{2,}").unwrap());
    let s = dash_re.replace_all(&s, "、");
    let ell_re = ELL_RE.get_or_init(|| Regex::new(r"[…]{2,}").unwrap());
    let s = ell_re.replace_all(&s, "…");
    let dot_re = DOT_RE.get_or_init(|| Regex::new(r"[・]{3,}").unwrap());
    let s = dot_re.replace_all(&s, "…");
    let ws_re = WS_RE.get_or_init(|| Regex::new(r"\s{2,}").unwrap());
    let s = ws_re.replace_all(&s, " ");
    s.trim_start_matches('、').trim().to_string()
}

fn split_unpunctuated_chunk(text: &str, max_chars: usize) -> Vec<String> {
    if text.chars().count() <= max_chars || max_chars == 0 {
        return vec![text.to_string()];
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut start = 0usize;
    while start < chars.len() {
        let remaining = chars.len() - start;
        if remaining <= max_chars {
            let piece: String = chars[start..].iter().collect();
            let t = piece.trim().to_string();
            if !t.is_empty() {
                out.push(t);
            }
            break;
        }
        let end_limit = start + max_chars;
        // Prefer splitting at a natural clause boundary (`、`, `,`, space) in the second half of the window
        let min_break = start + (max_chars / 2).max(1);
        let mut cut = end_limit;
        for idx in (min_break..end_limit).rev() {
            if matches!(chars[idx], '、' | ',' | '，' | '　' | ' ' | '・' | '…') {
                cut = idx + 1;
                break;
            }
        }
        let piece: String = chars[start..cut].iter().collect();
        let t = piece.trim().to_string();
        if !t.is_empty() {
            out.push(t);
        }
        start = cut;
    }
    out
}

fn split_long_narration(text: &str, max_chars: usize) -> Vec<String> {
    if text.chars().count() <= max_chars {
        return vec![text.to_string()];
    }
    let mut sentences: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        cur.push(ch);
        if matches!(ch, '。' | '！' | '？' | '!' | '?' | '\n') {
            let t = cur.trim().to_string();
            if !t.is_empty() {
                sentences.push(t);
            }
            cur.clear();
        }
    }
    if !cur.trim().is_empty() {
        sentences.push(cur.trim().to_string());
    }
    if sentences.is_empty() {
        return split_unpunctuated_chunk(text, max_chars);
    }

    let mut chunks = Vec::new();
    let mut buf = String::new();
    for sent in sentences {
        let sent_len = sent.chars().count();
        if sent_len > max_chars {
            if !buf.is_empty() {
                chunks.push(std::mem::take(&mut buf));
            }
            chunks.extend(split_unpunctuated_chunk(&sent, max_chars));
            continue;
        }
        let combined_len = buf.chars().count() + sent_len;
        if !buf.is_empty() && combined_len > max_chars {
            chunks.push(buf.clone());
            buf.clear();
        }
        buf.push_str(&sent);
    }
    if !buf.is_empty() {
        chunks.push(buf);
    }
    chunks
}

fn score_text_emotions(text: &str) -> (Emotion, f32) {
    let low = text.to_lowercase();
    const ANGRY: &[(&str, f32)] = &[
        ("叫", 1.8), ("怒鳴", 2.4), ("怒", 2.0), ("睨", 1.8), ("許さ", 2.0),
        ("ふざけ", 2.2), ("殺", 1.8), ("くそ", 2.0), ("クソ", 2.0), ("黙れ", 2.4),
        ("貴様", 1.8), ("てめえ", 2.2), ("激怒", 2.4), ("裏切", 1.6),
        ("화나", 2.2), ("분노", 2.4), ("소리쳤", 2.0), ("닥쳐", 2.4), ("용서", 1.8),
        ("furious", 2.2), ("angry", 2.0), ("shouted", 1.8), ("shut up", 2.2),
    ];
    const SAD: &[(&str, f32)] = &[
        ("泣", 2.2), ("涙", 2.2), ("悲", 2.2), ("辛", 2.0), ("苦し", 1.8),
        ("寂し", 1.8), ("絶望", 2.2), ("情けな", 1.8), ("虚し", 1.8), ("ごめん", 1.6),
        ("눈물", 2.2), ("슬프", 2.2), ("울었", 2.2), ("외롭", 1.8), ("절망", 2.2), ("미안", 1.6),
        ("tears", 2.2), ("cried", 2.2), ("sad", 2.0), ("despair", 2.2), ("lonely", 1.8),
    ];
    const HAPPY: &[(&str, f32)] = &[
        ("笑", 2.0), ("嬉", 2.4), ("楽", 1.8), ("歓声", 2.2), ("喜", 2.4),
        ("微笑", 1.8), ("笑顔", 2.2), ("幸せ", 2.2), ("ありがと", 1.8), ("大好き", 2.0),
        ("기쁘", 2.4), ("웃었", 2.0), ("행복", 2.2), ("미소", 1.8), ("고마워", 1.8), ("사랑", 1.8),
        ("smiled", 2.0), ("laughed", 2.0), ("happy", 2.2), ("delighted", 2.2), ("thank you", 1.6),
    ];
    const FEAR: &[(&str, f32)] = &[
        ("怖", 2.2), ("恐怖", 2.5), ("震", 2.0), ("怯", 2.3), ("恐ろ", 2.2),
        ("悲鳴", 2.2), ("危な", 1.8), ("絶体絶命", 2.2), ("凍りつ", 2.0), ("息を呑", 1.8),
        ("무섭", 2.2), ("공포", 2.5), ("떨렸", 2.0), ("비명", 2.2), ("얼어붙", 2.0),
        ("terrified", 2.5), ("scared", 2.2), ("trembled", 2.0), ("screamed", 2.2),
    ];
    const SURPRISE: &[(&str, f32)] = &[
        ("驚", 2.2), ("まさか", 2.0), ("えっ", 2.2), ("なっ", 1.8), ("信じられ", 1.8),
        ("目を見開", 2.2), ("！？", 2.2), ("!?", 2.2), ("嘘", 1.6),
        ("놀랐", 2.2), ("설마", 2.0), ("믿을 수 없", 1.8), ("눈을 크게", 2.2),
        ("surprised", 2.2), ("shocked", 2.2), ("unbelievable", 1.8),
    ];
    const DISGUST: &[(&str, f32)] = &[
        ("嫌", 1.8), ("呆", 2.0), ("うんざり", 2.3), ("最低", 2.0), ("気持ち悪", 2.2),
        ("ため息", 1.6), ("げんなり", 2.0), ("馬鹿", 1.5),
        ("짜증", 2.2), ("역겨", 2.3), ("최악", 2.0), ("한숨", 1.6), ("지긋지긋", 2.2),
        ("disgusting", 2.3), ("annoying", 1.8), ("sighed", 1.5),
    ];

    let buckets: [(Emotion, &[(&str, f32)]); 6] = [
        (Emotion::Angry, ANGRY),
        (Emotion::Sad, SAD),
        (Emotion::Happy, HAPPY),
        (Emotion::Fear, FEAR),
        (Emotion::Surprise, SURPRISE),
        (Emotion::Disgust, DISGUST),
    ];

    let mut best_emo = Emotion::Neutral;
    let mut best_score = 0.0f32;
    for (emo, cues) in buckets {
        let mut score = 0.0f32;
        for (kw, w) in cues {
            if low.contains(kw) {
                score += *w;
            }
        }
        if score > best_score {
            best_score = score;
            best_emo = emo;
        }
    }

    if best_score < 1.5 {
        if text.contains("！？") || text.contains("!?") {
            return (Emotion::Surprise, 1.35);
        }
        return (Emotion::Neutral, 1.0);
    }

    let excl_boost = if text.contains('！') || text.contains('!') {
        0.18
    } else {
        0.0
    };
    let intensity = (1.1 + best_score * 0.14 + excl_boost).clamp(1.0, 1.8);
    (best_emo, (intensity * 100.0).round() / 100.0)
}

/// Segment raw text (novel, essay, markdown) into emotion-tagged utterances.
pub fn build_utterances_from_text(episode: &str, raw_text: &str) -> Vec<Utterance> {
    static QUOTE_RE: OnceLock<Regex> = OnceLock::new();
    let quote_re = QUOTE_RE
        .get_or_init(|| Regex::new(r"(「[^」]+」|『[^』]+』|“[^”]+”|（[^）]{3,}）)").unwrap());
    let mut utterances = Vec::new();
    let mut idx = 0usize;

    for raw_line in raw_text.lines() {
        if utterances.len() >= MAX_UTTERANCES_PER_SESSION {
            break;
        }
        let line_trim = raw_line.trim();
        if line_trim.is_empty() {
            continue;
        }
        let is_heading = line_trim.starts_with('#')
            || (line_trim.starts_with('第')
                && (line_trim.contains('話') || line_trim.contains('章'))
                && line_trim.chars().count() <= 40);
        let stripped_heading = line_trim.trim_start_matches('#').trim();
        let cleaned_line = clean_text_for_tts(stripped_heading);
        if cleaned_line.is_empty() {
            continue;
        }

        if is_heading {
            utterances.push(Utterance {
                index: idx,
                episode: episode.to_string(),
                kind: UtteranceKind::Heading,
                text: cleaned_line,
                emotion: Emotion::Neutral,
                intensity: 1.0,
                pause_after_ms: 800,
                has_emphasis: false,
            });
            idx += 1;
            continue;
        }

        // Split quotes / monologues from surrounding narration
        let mut last = 0usize;
        let mut narr_buf = String::new();
        let flush_narr = |buf: &mut String, out: &mut Vec<Utterance>, idx_ref: &mut usize| {
            let t = clean_text_for_tts(buf);
            buf.clear();
            if t.is_empty() {
                return;
            }
            for chunk in split_long_narration(&t, 110) {
                if out.len() >= MAX_UTTERANCES_PER_SESSION {
                    break;
                }
                let (emo, intensity) = score_text_emotions(&chunk);
                out.push(Utterance {
                    index: *idx_ref,
                    episode: episode.to_string(),
                    kind: UtteranceKind::Narration,
                    text: chunk,
                    emotion: emo,
                    intensity,
                    pause_after_ms: 340,
                    has_emphasis: false,
                });
                *idx_ref += 1;
            }
        };

        for m in quote_re.find_iter(&cleaned_line) {
            if m.start() > last {
                narr_buf.push_str(&cleaned_line[last..m.start()]);
            }
            let seg = m.as_str();
            let inner = seg
                .trim_start_matches(['「', '『', '“', '（'])
                .trim_end_matches(['」', '』', '”', '）'])
                .trim();
            // Short inline terms like 「魔法」 inside narration stay part of narration
            let is_spoken = inner.chars().count() >= 5
                || inner.contains('。')
                || inner.contains('！')
                || inner.contains('？')
                || inner.contains('!')
                || inner.contains('?');
            if is_spoken && !inner.is_empty() {
                flush_narr(&mut narr_buf, &mut utterances, &mut idx);
                if utterances.len() >= MAX_UTTERANCES_PER_SESSION {
                    break;
                }
                let kind = if seg.starts_with('（') {
                    UtteranceKind::Monologue
                } else {
                    UtteranceKind::Dialogue
                };
                let cleaned_inner = clean_text_for_tts(inner);
                if !cleaned_inner.is_empty() {
                    let has_emph = inner.contains('！') || inner.contains('!');
                    for chunk in split_long_narration(&cleaned_inner, 110) {
                        if utterances.len() >= MAX_UTTERANCES_PER_SESSION {
                            break;
                        }
                        let (emo, intensity) = score_text_emotions(&chunk);
                        utterances.push(Utterance {
                            index: idx,
                            episode: episode.to_string(),
                            kind,
                            text: chunk,
                            emotion: emo,
                            intensity,
                            pause_after_ms: if kind == UtteranceKind::Monologue { 420 } else { 320 },
                            has_emphasis: has_emph,
                        });
                        idx += 1;
                    }
                }
            } else {
                narr_buf.push_str(seg);
            }
            last = m.end();
        }
        if last < cleaned_line.len() {
            narr_buf.push_str(&cleaned_line[last..]);
        }
        flush_narr(&mut narr_buf, &mut utterances, &mut idx);
    }

    utterances
}

/// Extract title and emotion-tagged utterances from an EPUB3/EPUB2 archive (100% Safe Rust).
pub fn load_epub_document(
    path: &Path,
    episode_spec: Option<&str>,
) -> Result<NarrationDocument, String> {
    if is_blocked_drop_target(path) {
        return Err("機密ファイルは朗読できません。".to_string());
    }
    let file = fs::File::open(path).map_err(|e| format!("EPUBを開けません: {e}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("EPUB ZIP解析エラー: {e}"))?;

    let mut title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("EPUB")
        .to_string();
    let mut chapter_names: Vec<String> = Vec::new();
    static TITLE_RE: OnceLock<Regex> = OnceLock::new();
    let title_re = TITLE_RE
        .get_or_init(|| Regex::new(r"(?is)<(?:dc:)?title\b[^>]*>(.*?)</(?:dc:)?title>").unwrap());

    for i in 0..archive.len() {
        let mut entry = match archive.by_index(i) {
            Ok(e) => e,
            Err(_) => continue,
        };
        let name = entry.name().to_string();
        if name.contains("..") || name.starts_with('/') {
            continue;
        }
        let low = name.to_ascii_lowercase();
        if low.ends_with(".opf") {
            let mut opf = String::new();
            if entry
                .by_ref()
                .take(256 * 1024)
                .read_to_string(&mut opf)
                .is_ok()
            {
                if let Some(cap) = title_re.captures(&opf) {
                    let t = decode_html_entities(cap[1].trim());
                    if !t.is_empty() {
                        title = t;
                    }
                }
            }
        } else if (low.ends_with(".xhtml") || low.ends_with(".html") || low.ends_with(".htm"))
            && !low.contains("nav.")
            && !low.contains("toc.")
            && !low.contains("cover.")
        {
            chapter_names.push(name);
        }
    }

    chapter_names.sort();
    // Prefer episodes/ep_*.xhtml if present (narou_epub convention)
    let ep_only: Vec<String> = chapter_names
        .iter()
        .filter(|n| n.contains("episodes/ep_") || n.contains("ep_"))
        .cloned()
        .collect();
    if !ep_only.is_empty() {
        chapter_names = ep_only;
    }

    if chapter_names.is_empty() {
        return Err("EPUB内に朗読可能な本文（XHTML/HTML）が見つかりませんでした。".to_string());
    }

    // Episode filter: default to first chapter if spec is None/empty; "all" reads up to MAX_UTTERANCES_PER_SESSION
    let selected_chapters: Vec<String> = match episode_spec.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        Some(spec) if spec.eq_ignore_ascii_case("all") => chapter_names,
        Some(spec) => {
            if let Ok(n) = spec.parse::<usize>() {
                let idx = n.saturating_sub(1).min(chapter_names.len() - 1);
                vec![chapter_names[idx].clone()]
            } else {
                let matched: Vec<String> = chapter_names
                    .iter()
                    .filter(|c| c.to_ascii_lowercase().contains(&spec.to_ascii_lowercase()))
                    .cloned()
                    .collect();
                if matched.is_empty() {
                    vec![chapter_names[0].clone()]
                } else {
                    matched
                }
            }
        }
        None => chapter_names.into_iter().take(3).collect(),
    };

    static BLOCK_RE: OnceLock<Regex> = OnceLock::new();
    let block_re = BLOCK_RE.get_or_init(|| {
        Regex::new(r"(?is)<(h[1-4]|p|div)\b[^>]*>(.*?)</(?:h[1-4]|p|div)>").unwrap()
    });
    let mut total_bytes = 0usize;
    let mut all_utterances: Vec<Utterance> = Vec::new();

    for ch_name in selected_chapters {
        if all_utterances.len() >= MAX_UTTERANCES_PER_SESSION || total_bytes >= MAX_NARRATION_TEXT_BYTES {
            break;
        }
        let Ok(mut entry) = archive.by_name(&ch_name) else {
            continue;
        };
        let mut raw_html = String::new();
        let remaining = MAX_NARRATION_TEXT_BYTES.saturating_sub(total_bytes) as u64;
        if entry.by_ref().take(remaining).read_to_string(&mut raw_html).is_err() {
            continue;
        }
        total_bytes += raw_html.len();

        let ep_label = Path::new(&ch_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("ep_1")
            .to_string();

        let mut ep_lines = Vec::new();
        for cap in block_re.captures_iter(&raw_html) {
            let tag = cap[1].to_ascii_lowercase();
            let (plain, _emph) = normalize_xhtml_block_for_tts(&cap[2]);
            if plain.is_empty() {
                continue;
            }
            if tag.starts_with('h') {
                ep_lines.push(format!("# {plain}"));
            } else {
                ep_lines.push(plain);
            }
        }
        if ep_lines.is_empty() {
            let (plain, _) = normalize_xhtml_block_for_tts(&raw_html);
            if !plain.is_empty() {
                ep_lines.push(plain);
            }
        }

        let mut ch_utts = build_utterances_from_text(&ep_label, &ep_lines.join("\n"));
        for u in &mut ch_utts {
            u.index = all_utterances.len();
            if all_utterances.len() < MAX_UTTERANCES_PER_SESSION {
                all_utterances.push(u.clone());
            }
        }
    }

    if all_utterances.is_empty() {
        return Err("EPUBから朗読テキストを抽出できませんでした。".to_string());
    }

    Ok(NarrationDocument {
        title,
        source_kind: "epub".to_string(),
        utterances: all_utterances,
    })
}

/// Load a plain text (`.txt`) or Markdown (`.md`) file into emotion-tagged utterances.
pub fn load_text_file_document(path: &Path) -> Result<NarrationDocument, String> {
    if is_blocked_drop_target(path) {
        return Err("機密ファイルは朗読できません。".to_string());
    }
    let raw_bytes = fs::read(path).map_err(|e| format!("ファイルを読めません: {e}"))?;
    let capped = if raw_bytes.len() > MAX_NARRATION_TEXT_BYTES {
        &raw_bytes[..MAX_NARRATION_TEXT_BYTES]
    } else {
        &raw_bytes[..]
    };
    let text = match String::from_utf8(capped.to_vec()) {
        Ok(s) => s,
        Err(_) => {
            let (decoded, _, _) = encoding_rs::SHIFT_JIS.decode(capped);
            decoded.into_owned()
        }
    };
    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Text")
        .to_string();
    let utterances = build_utterances_from_text("text", &text);
    if utterances.is_empty() {
        return Err("ファイル内に朗読可能なテキストがありませんでした。".to_string());
    }
    Ok(NarrationDocument {
        title,
        source_kind: path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("txt")
            .to_ascii_lowercase(),
        utterances,
    })
}

/// Load either `.epub`, `.txt`, or `.md` automatically based on extension.
pub fn load_narration_document(
    path: &Path,
    episode_spec: Option<&str>,
) -> Result<NarrationDocument, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "epub" {
        load_epub_document(path, episode_spec)
    } else {
        load_text_file_document(path)
    }
}

/// Resolve the best AivisSpeech / VOICEVOX `(style_id, speaker_name)` for a given `(preset, kind, emotion)`.
/// Follows the user's preferred narrator ranking (`まい` -> `天深シノ` -> `小夜/SAYO` -> `みちのくあいり`).
pub fn resolve_emotional_speaker(
    voices: &[TtsVoiceOption],
    preset: NarratorPreset,
    kind: UtteranceKind,
    emotion: Emotion,
    fallback_speaker: Option<i64>,
) -> Option<(i64, String)> {
    resolve_emotional_speaker_with_override(voices, preset, kind, emotion, None, fallback_speaker)
}

/// Resolve `(style_id, speaker_name)` honoring an explicit user-selected speaker model (`explicit_speaker_id`)
/// when configured (e.g., for Kindle narration), while still adapting emotional styles within that speaker.
pub fn resolve_emotional_speaker_with_override(
    voices: &[TtsVoiceOption],
    preset: NarratorPreset,
    kind: UtteranceKind,
    emotion: Emotion,
    explicit_speaker_id: Option<i64>,
    fallback_speaker: Option<i64>,
) -> Option<(i64, String)> {
    if voices.is_empty() {
        return explicit_speaker_id
            .or(fallback_speaker)
            .map(|id| (id, format!("speaker:{id}")));
    }

    let explicit_match = explicit_speaker_id
        .and_then(|eid| voices.iter().find(|v| v.style_id == eid));

    let speaker_prefs: &[&str] = match preset {
        NarratorPreset::Mai => &["まい"],
        NarratorPreset::Shino => &["天深シノ"],
        NarratorPreset::Sayo => &["小夜/SAYO", "小夜"],
        NarratorPreset::Airi => &["みちのくあいり"],
        NarratorPreset::Auto => &["まい", "天深シノ", "小夜/SAYO", "みちのくあいり", "morioki", "まお"],
    };

    let chosen_speaker_name: String = explicit_match
        .map(|v| v.speaker_name.clone())
        .or_else(|| {
            speaker_prefs.iter().find_map(|kw| {
                voices
                    .iter()
                    .find(|v| v.speaker_name.contains(kw))
                    .map(|v| v.speaker_name.clone())
            })
        })
        .or_else(|| {
            fallback_speaker.and_then(|fid| {
                voices
                    .iter()
                    .find(|v| v.style_id == fid)
                    .map(|v| v.speaker_name.clone())
            })
        })
        .unwrap_or_else(|| voices[0].speaker_name.clone());

    let sp_styles: Vec<&TtsVoiceOption> = voices
        .iter()
        .filter(|v| v.speaker_name == chosen_speaker_name)
        .collect();

    let style_prefs: &[&str] = match (kind, emotion) {
        (UtteranceKind::Heading | UtteranceKind::Narration, _) => {
            &["ノーマル", "標準", "おちつき", "ふつー"]
        }
        (UtteranceKind::Monologue, _) => &["ささやき", "せつなめ", "おちつき", "ノーマル", "標準"],
        (UtteranceKind::Dialogue, Emotion::Happy) => {
            &["喜び", "じょうきげん", "あまあま", "たのしい", "ノーマル", "標準"]
        }
        (UtteranceKind::Dialogue, Emotion::Surprise) => {
            &["驚き", "じょうきげん", "喜び", "ノーマル", "標準"]
        }
        (UtteranceKind::Dialogue, Emotion::Angry) => {
            &["怒り", "ふきげん", "ツンギレ", "不機嫌", "ノーマル", "標準"]
        }
        (UtteranceKind::Dialogue, Emotion::Disgust) => {
            &["嫌悪", "ふきげん", "からかい", "ノーマル", "標準"]
        }
        (UtteranceKind::Dialogue, Emotion::Sad) => {
            &["悲しみ", "ささやき", "せつなめ", "かなしみ", "ノーマル", "標準"]
        }
        (UtteranceKind::Dialogue, Emotion::Fear) => {
            &["恐怖", "ささやき", "悲しみ", "せつなめ", "ノーマル", "標準"]
        }
        (UtteranceKind::Dialogue, Emotion::Neutral) => &["ノーマル", "標準", "ふつー", "おちつき"],
    };

    for kw in style_prefs {
        if let Some(v) = sp_styles.iter().find(|v| v.style_name.contains(kw)) {
            return Some((v.style_id, v.speaker_name.clone()));
        }
    }
    if let Some(em) = explicit_match {
        return Some((em.style_id, em.speaker_name.clone()));
    }
    sp_styles
        .first()
        .map(|v| (v.style_id, v.speaker_name.clone()))
}

/// Compute AivisSpeech / VOICEVOX emotional prosody parameters (`speedScale`, `pitchScale`,
/// `intonationScale`, `volumeScale`, `tempoDynamicsScale`) faithfully ported from `narrator.py`.
pub fn compute_emotional_prosody(
    utt: &Utterance,
    preset: NarratorPreset,
    user_speed: f32,
    user_intonation: f32,
) -> EmotionProsody {
    let speed_mul = crate::config_store::clamp_voice_speed(user_speed) as f64;
    let inton_mul = crate::config_store::clamp_voice_intonation(user_intonation) as f64;

    let (mut speed, pitch, mut intonation, mut volume): (f64, f64, f64, f64) = match utt.kind {
        UtteranceKind::Heading => (0.94, 0.0, 1.00, 1.0),
        UtteranceKind::Narration => match preset {
            NarratorPreset::Sayo => (0.96, 0.0, 1.05, 1.0),
            _ => (0.97, 0.0, 1.04, 1.0),
        },
        UtteranceKind::Dialogue | UtteranceKind::Monologue => {
            let delta = (utt.intensity - 1.0).max(0.0) as f64;
            match utt.emotion {
                Emotion::Happy => (1.00 + 0.02 * delta, 0.008 * delta, 1.12 + 0.10 * delta, 1.0),
                Emotion::Sad => (0.94 - 0.03 * delta, -0.010 * delta, 1.08 + 0.06 * delta, 0.96),
                Emotion::Angry => (1.01 + 0.03 * delta, 0.005 * delta, 1.16 + 0.14 * delta, 1.03),
                Emotion::Fear => (0.95 + 0.02 * delta, 0.005 * delta, 1.10 + 0.08 * delta, 0.94),
                Emotion::Surprise => (1.01 + 0.03 * delta, 0.010 * delta, 1.16 + 0.12 * delta, 1.02),
                Emotion::Disgust => (0.95, -0.008, 1.08 + 0.06 * delta, 0.98),
                Emotion::Neutral => (0.98, 0.0, 1.06, 1.0),
            }
        }
    };

    if utt.kind == UtteranceKind::Monologue {
        speed = speed.min(0.95);
        volume *= if preset == NarratorPreset::Shino { 0.92 } else { 0.88 };
    }
    if utt.has_emphasis {
        intonation += 0.05;
    }

    let final_speed = (speed * speed_mul).clamp(0.75, 1.30);
    let final_pitch = pitch.clamp(-0.04, 0.04);
    let final_inton = (intonation * inton_mul).clamp(0.85, 1.50);
    let final_vol = volume.clamp(0.75, 1.15);
    let tempo_dynamics = (0.96 + (final_inton - 1.0) * 0.65).clamp(0.75, 1.40);

    EmotionProsody {
        speed_scale: (final_speed * 1000.0).round() / 1000.0,
        pitch_scale: (final_pitch * 1000.0).round() / 1000.0,
        intonation_scale: (final_inton * 1000.0).round() / 1000.0,
        volume_scale: (final_vol * 1000.0).round() / 1000.0,
        tempo_dynamics_scale: (tempo_dynamics * 1000.0).round() / 1000.0,
    }
}

/// Synthesize a single utterance WAV via AivisSpeech / VOICEVOX with full emotional prosody.
pub fn synthesize_emotional_wav_bytes(
    base: &str,
    speaker: i64,
    text: &str,
    prosody: &EmotionProsody,
) -> Result<Vec<u8>, String> {
    let client = Client::builder()
        .connect_timeout(Duration::from_millis(1200))
        .timeout(Duration::from_secs(35))
        .build()
        .map_err(|e| e.to_string())?;
    let mut query_url =
        Url::parse(&format!("{}/audio_query", base.trim_end_matches('/')))
            .map_err(|e| e.to_string())?;
    query_url
        .query_pairs_mut()
        .append_pair("text", text)
        .append_pair("speaker", &speaker.to_string());

    let q_resp = client.post(query_url).send().map_err(|e| e.to_string())?;
    if !q_resp.status().is_success() {
        return Err(format!("audio_query HTTP {}", q_resp.status()));
    }
    let mut query_json = q_resp.json::<Value>().map_err(|e| e.to_string())?;
    if let Some(obj) = query_json.as_object_mut() {
        obj.insert("speedScale".to_string(), json!(prosody.speed_scale));
        obj.insert("pitchScale".to_string(), json!(prosody.pitch_scale));
        obj.insert("intonationScale".to_string(), json!(prosody.intonation_scale));
        obj.insert("volumeScale".to_string(), json!(prosody.volume_scale));
        obj.insert("prePhonemeLength".to_string(), json!(0.05));
        obj.insert("postPhonemeLength".to_string(), json!(0.08));
        if obj.contains_key("tempoDynamicsScale") {
            obj.insert(
                "tempoDynamicsScale".to_string(),
                json!(prosody.tempo_dynamics_scale),
            );
        }
    }

    let synth_url = format!("{}/synthesis?speaker={speaker}", base.trim_end_matches('/'));
    let s_resp = client
        .post(synth_url)
        .json(&query_json)
        .send()
        .map_err(|e| e.to_string())?;
    if !s_resp.status().is_success() {
        return Err(format!("synthesis HTTP {}", s_resp.status()));
    }
    let wav = s_resp.bytes().map_err(|e| e.to_string())?.to_vec();
    if wav.len() < 44 {
        return Err("synthesized audio payload too small".to_string());
    }
    Ok(wav)
}

fn synthesize_emotional_wav_with_retry(
    base: &str,
    speaker: i64,
    text: &str,
    prosody: &EmotionProsody,
    my_gen: u64,
) -> Result<Vec<u8>, String> {
    match synthesize_emotional_wav_bytes(base, speaker, text, prosody) {
        Ok(wav) => Ok(wav),
        Err(first_err) => {
            if NARRATION_STOP.load(Ordering::SeqCst)
                || NARRATION_GEN.load(Ordering::SeqCst) != my_gen
            {
                return Err(first_err);
            }
            std::thread::sleep(Duration::from_millis(350));
            if NARRATION_STOP.load(Ordering::SeqCst)
                || NARRATION_GEN.load(Ordering::SeqCst) != my_gen
            {
                return Err(first_err);
            }
            synthesize_emotional_wav_bytes(base, speaker, text, prosody).map_err(|e| {
                format!("{first_err} (retry: {e})")
            })
        }
    }
}

enum NarratorAudioBackend {
    Http(String),
    EdgeTts,
    OsNative,
}

fn play_mp3_interruptible(path: &Path, my_gen: u64) -> bool {
    let mut cmd = {
        #[cfg(target_os = "macos")]
        {
            let mut c = Command::new("afplay");
            c.arg(path);
            c
        }
        #[cfg(target_os = "windows")]
        {
            let ps = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName PresentationCore
$p = New-Object System.Windows.Media.MediaPlayer
$p.Open([Uri]::new($env:NANIKAAI_MP3))
$sw = [System.Diagnostics.Stopwatch]::StartNew()
while (-not $p.NaturalDuration.HasTimeSpan -and $sw.ElapsedMilliseconds -lt 3000) { Start-Sleep -Milliseconds 40 }
$p.Play()
$ms = if ($p.NaturalDuration.HasTimeSpan) { [int]$p.NaturalDuration.TimeSpan.TotalMilliseconds + 180 } else { 3000 }
Start-Sleep -Milliseconds ([Math]::Min($ms, 60000))
$p.Stop(); $p.Close()
"#;
            let mut c = Command::new("powershell");
            c.args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", ps]);
            c.env("NANIKAAI_MP3", path);
            c
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let mut c = Command::new("ffplay");
            c.args(["-nodisp", "-autoexit", "-loglevel", "quiet"]).arg(path);
            c
        }
    };

    let Ok(child) = cmd.spawn() else {
        return false;
    };
    if let Ok(mut guard) = active_child_slot().lock() {
        *guard = Some(child);
    }

    loop {
        if should_interrupt_utterance(my_gen) {
            interrupt_active_audio_child();
            return false;
        }
        let done = if let Ok(mut guard) = active_child_slot().lock() {
            if let Some(ref mut ch) = *guard {
                match ch.try_wait() {
                    Ok(Some(_)) => {
                        *guard = None;
                        true
                    }
                    Ok(None) => false,
                    Err(_) => {
                        *guard = None;
                        true
                    }
                }
            } else {
                true
            }
        } else {
            true
        };
        if done {
            return true;
        }
        std::thread::sleep(Duration::from_millis(35));
    }
}

fn speak_utterance_non_http(
    backend: &NarratorAudioBackend,
    speaker_id: i64,
    text: &str,
    speed: f32,
    my_gen: u64,
) {
    if matches!(backend, NarratorAudioBackend::EdgeTts) {
        let short_name = edge_tts_short_name_for_id(speaker_id).unwrap_or("ja-JP-NanamiNeural");
        let tmp_mp3 = std::env::temp_dir().join(format!(
            "nanikaai_narrate_edge_{}_{}.mp3",
            std::process::id(),
            my_gen
        ));
        let ok = match synthesize_edge_tts_mp3_to_file(short_name, text, speed, "+0Hz", &tmp_mp3) {
            Ok(()) => {
                if NARRATION_STOP.load(Ordering::SeqCst)
                    || NARRATION_GEN.load(Ordering::SeqCst) != my_gen
                {
                    false
                } else {
                    play_mp3_interruptible(&tmp_mp3, my_gen)
                }
            }
            Err(_) => false,
        };
        let _ = fs::remove_file(&tmp_mp3);
        if ok {
            return;
        }
        if NARRATION_STOP.load(Ordering::SeqCst) || NARRATION_GEN.load(Ordering::SeqCst) != my_gen {
            return;
        }
    }
    let os_voice = if is_os_tts_style_id(speaker_id) {
        resolve_os_tts_voice_by_id(speaker_id)
    } else {
        None
    };
    try_os_tts_blocking_with_voice(0, KeroVoiceArchetype::Boyish, text, os_voice.as_ref(), speed);
}

fn play_wav_interruptible(path: &Path, my_gen: u64) -> bool {
    let mut cmd = {
        #[cfg(target_os = "macos")]
        {
            let mut c = Command::new("afplay");
            c.arg(path);
            c
        }
        #[cfg(target_os = "windows")]
        {
            let mut c = Command::new("powershell");
            c.args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                "(New-Object Media.SoundPlayer $env:NANIKAAI_WAV).PlaySync()",
            ]);
            c.env("NANIKAAI_WAV", path);
            c
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let mut c = Command::new("aplay");
            c.args(["-q"]).arg(path);
            c
        }
    };

    let Ok(child) = cmd.spawn() else {
        return false;
    };
    if let Ok(mut guard) = active_child_slot().lock() {
        *guard = Some(child);
    }

    loop {
        if should_interrupt_utterance(my_gen) {
            interrupt_active_audio_child();
            return false;
        }
        let finished = {
            if let Ok(mut guard) = active_child_slot().lock() {
                if let Some(ref mut ch) = *guard {
                    match ch.try_wait() {
                        Ok(Some(st)) => {
                            *guard = None;
                            Some(st.success())
                        }
                        Ok(None) => None,
                        Err(_) => {
                            *guard = None;
                            Some(false)
                        }
                    }
                } else {
                    Some(false)
                }
            } else {
                Some(false)
            }
        };
        if let Some(ok) = finished {
            return ok;
        }
        std::thread::sleep(Duration::from_millis(45));
    }
}

/// Start emotional AivisSpeech narration in the background, syncing mascot facial expressions
/// and subtitle balloons in real time without polluting chat history.
/// Starts emotional narration in a background thread with optional bookmark resume & sentence seek.
#[allow(clippy::too_many_arguments)]
pub fn start_narration_async(
    doc: NarrationDocument,
    preset: NarratorPreset,
    voicevox_url: String,
    tts_engine: String,
    fallback_speaker: Option<i64>,
    user_speed: f32,
    user_intonation: f32,
    ui_lang: UiLang,
    dry_run: bool,
    on_balloon: Arc<dyn Fn(Vec<DialogueAction>) + Send + Sync>,
    on_status: Option<Arc<dyn Fn(String) + Send + Sync>>,
) -> NarrationStatus {
    start_narration_async_with_options(
        doc,
        preset,
        voicevox_url,
        tts_engine,
        fallback_speaker,
        user_speed,
        user_intonation,
        ui_lang,
        dry_run,
        None,
        None,
        false,
        on_balloon,
        on_status,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn start_narration_async_with_options(
    doc: NarrationDocument,
    preset: NarratorPreset,
    voicevox_url: String,
    tts_engine: String,
    fallback_speaker: Option<i64>,
    user_speed: f32,
    user_intonation: f32,
    ui_lang: UiLang,
    dry_run: bool,
    source_key_override: Option<String>,
    start_index: Option<usize>,
    resume_bookmark: bool,
    on_balloon: Arc<dyn Fn(Vec<DialogueAction>) + Send + Sync>,
    on_status: Option<Arc<dyn Fn(String) + Send + Sync>>,
) -> NarrationStatus {
    stop_narration();
    let my_gen = NARRATION_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    NARRATION_STOP.store(false, Ordering::SeqCst);
    NARRATION_PAUSED.store(false, Ordering::SeqCst);
    NARRATION_SKIP_DELTA.store(0, Ordering::SeqCst);

    let total = doc.utterances.len();
    let source_key = source_key_override
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| narration_source_key(None, &doc.title));
    let start_idx = resolve_start_index(total, &source_key, start_index, resume_bookmark);
    let initial_utt = doc.utterances.get(start_idx);

    let initial = NarrationStatus {
        active: !dry_run,
        paused: false,
        title: doc.title.clone(),
        source_kind: doc.source_kind.clone(),
        source_key: source_key.clone(),
        preset: preset.as_str().to_string(),
        speaker_name: String::new(),
        current_index: if total > 0 { start_idx + 1 } else { 0 },
        total_utterances: total,
        current_emotion: initial_utt
            .map(|u| u.emotion.as_str().to_string())
            .unwrap_or_else(|| "Neutral".to_string()),
        current_text: initial_utt.map(|u| u.text.clone()).unwrap_or_default(),
        last_error: String::new(),
    };
    if let Ok(mut st) = status_slot().lock() {
        *st = initial.clone();
    }
    if dry_run {
        return initial;
    }

    std::thread::spawn(move || {
        let mode_norm = crate::config_store::normalize_tts_engine(&tts_engine);
        let ready = ensure_tts_engine_ready_with_mode_blocking(&voicevox_url, &mode_norm, true);
        let (backend, voices) = if let Some(base_url) = ready.base_url {
            let v = fetch_voices_from_engine(&base_url).unwrap_or_default();
            (NarratorAudioBackend::Http(base_url), v)
        } else if mode_norm == "edge-tts" {
            (NarratorAudioBackend::EdgeTts, ready.voices)
        } else if mode_norm == "os" {
            (NarratorAudioBackend::OsNative, ready.voices)
        } else {
            let err_msg = match ui_lang {
                UiLang::Ko => "AivisSpeech / VOICEVOX 엔진을 찾지 못해 감정 낭독을 시작할 수 없어요.",
                UiLang::Ja => "AivisSpeech / VOICEVOX エンジンが見つからないため感情朗読を開始できません。",
                UiLang::En => "AivisSpeech / VOICEVOX engine was not found for emotional narration.",
            };
            if let Ok(mut st) = status_slot().lock() {
                st.active = false;
                st.paused = false;
                st.last_error = err_msg.to_string();
            }
            on_balloon(parse_dialogue(&format!("\\0\\s[3]{err_msg}\\e")));
            return;
        };

        let (prev_lbl, pause_lbl, resume_lbl, next_lbl, stop_lbl) = match ui_lang {
            UiLang::Ko => ("⏮ 이전", "⏸ 일시정지", "▶ 재개", "⏭ 다음", "⏹ 중지"),
            UiLang::Ja => ("⏮ 前文", "⏸ 一時停止", "▶ 再開", "⏭ 次文", "⏹ 停止"),
            UiLang::En => ("⏮ Prev", "⏸ Pause", "▶ Resume", "⏭ Next", "⏹ Stop"),
        };

        let mut i = start_idx;
        while i < total {
            if NARRATION_STOP.load(Ordering::SeqCst) || NARRATION_GEN.load(Ordering::SeqCst) != my_gen {
                break;
            }
            if NARRATION_PAUSED.load(Ordering::SeqCst) {
                let utt = &doc.utterances[i];
                let preview: String = utt.text.chars().take(90).collect();
                let emo_lbl = utt.emotion.label(ui_lang);
                let paused_script = format!(
                    "\\0\\s[0]\\_q⏸ [{}/{} · {emo_lbl}]\\n{preview}\\n\\q[{prev_lbl},__narrate_prev__] \\q[{resume_lbl},__narrate_toggle_pause__] \\q[{next_lbl},__narrate_next__] \\q[{stop_lbl},__narrate_stop__]\\_q\\e",
                    i + 1,
                    total
                );
                on_balloon(parse_dialogue(&paused_script));
                while NARRATION_PAUSED.load(Ordering::SeqCst) {
                    if NARRATION_STOP.load(Ordering::SeqCst)
                        || NARRATION_GEN.load(Ordering::SeqCst) != my_gen
                    {
                        break;
                    }
                    let delta = NARRATION_SKIP_DELTA.swap(0, Ordering::SeqCst);
                    if delta != 0 {
                        NARRATION_PAUSED.store(false, Ordering::SeqCst);
                        i = ((i as i64) + delta).clamp(0, (total - 1) as i64) as usize;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                if NARRATION_STOP.load(Ordering::SeqCst)
                    || NARRATION_GEN.load(Ordering::SeqCst) != my_gen
                {
                    break;
                }
            }

            let utt = &doc.utterances[i];
            let (speaker_id, sp_name) =
                resolve_emotional_speaker(&voices, preset, utt.kind, utt.emotion, fallback_speaker)
                    .unwrap_or_else(|| {
                        let fallback_lbl = match backend {
                            NarratorAudioBackend::EdgeTts => "Edge TTS (Nanami)".to_string(),
                            _ => "OS Native TTS".to_string(),
                        };
                        (fallback_speaker.unwrap_or(0), fallback_lbl)
                    });
            let prosody = compute_emotional_prosody(utt, preset, user_speed, user_intonation);

            if let Ok(mut st) = status_slot().lock() {
                st.active = true;
                st.paused = false;
                st.speaker_name = sp_name.clone();
                st.current_index = i + 1;
                st.current_emotion = utt.emotion.as_str().to_string();
                st.current_text = utt.text.clone();
            }
            save_narration_bookmark(NarrationBookmark {
                source_key: source_key.clone(),
                title: doc.title.clone(),
                source_kind: doc.source_kind.clone(),
                utterance_index: i,
                total_utterances: total,
                snippet: utt.text.chars().take(64).collect(),
                updated_at: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
            });
            if let Some(ref cb) = on_status {
                cb(format!(
                    "📖 {} [{}/{} · {}]",
                    doc.title,
                    i + 1,
                    total,
                    utt.emotion.label(ui_lang)
                ));
            }

            let preview: String = utt.text.chars().take(90).collect();
            let surf = utt.emotion.sakura_surface();
            let emo_lbl = utt.emotion.label(ui_lang);
            let script = format!(
                "\\0\\s[{surf}]\\_q📖 [{}/{} · {emo_lbl}]\\n{preview}\\n\\q[{prev_lbl},__narrate_prev__] \\q[{pause_lbl},__narrate_toggle_pause__] \\q[{next_lbl},__narrate_next__] \\q[{stop_lbl},__narrate_stop__]\\_q\\e",
                i + 1,
                total
            );
            on_balloon(parse_dialogue(&script));

            match &backend {
                NarratorAudioBackend::Http(base_url) => {
                    match synthesize_emotional_wav_bytes(base_url, speaker_id, &utt.text, &prosody) {
                        Ok(wav) => {
                            if !should_interrupt_utterance(my_gen) {
                                let tmp_wav = std::env::temp_dir().join(format!(
                                    "nanikaai_narrate_{}_{}.wav",
                                    std::process::id(),
                                    my_gen
                                ));
                                if fs::write(&tmp_wav, &wav).is_ok() {
                                    let _ = play_wav_interruptible(&tmp_wav, my_gen);
                                    let _ = fs::remove_file(&tmp_wav);
                                }
                            }
                        }
                        Err(e) => {
                            if let Ok(mut st) = status_slot().lock() {
                                st.last_error = e;
                            }
                            i += 1;
                            continue;
                        }
                    }
                }
                NarratorAudioBackend::EdgeTts | NarratorAudioBackend::OsNative => {
                    speak_utterance_non_http(&backend, speaker_id, &utt.text, prosody.speed_scale as f32, my_gen);
                }
            }

            let mut waited = 0u64;
            while waited < utt.pause_after_ms {
                if should_interrupt_utterance(my_gen) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(45));
                waited += 45;
            }

            if NARRATION_STOP.load(Ordering::SeqCst) || NARRATION_GEN.load(Ordering::SeqCst) != my_gen {
                break;
            }
            let skip_delta = NARRATION_SKIP_DELTA.swap(0, Ordering::SeqCst);
            if skip_delta != 0 {
                i = ((i as i64) + skip_delta).clamp(0, (total - 1) as i64) as usize;
                continue;
            }
            if NARRATION_PAUSED.load(Ordering::SeqCst) {
                continue;
            }
            i += 1;
        }

        let stopped_early =
            NARRATION_STOP.load(Ordering::SeqCst) || NARRATION_GEN.load(Ordering::SeqCst) != my_gen;
        if let Ok(mut st) = status_slot().lock() {
            if NARRATION_GEN.load(Ordering::SeqCst) == my_gen {
                st.active = false;
                st.paused = false;
            }
        }
        if !stopped_early {
            let _ = remove_narration_bookmark(&source_key);
            let done_msg = match ui_lang {
                UiLang::Ko => format!("\\0\\s[5]「{}」 낭독을 마쳤어요!\\e", doc.title),
                UiLang::Ja => format!("\\0\\s[5]「{}」の朗読が終わりましたよ！\\e", doc.title),
                UiLang::En => format!("\\0\\s[5]Finished reading \"{}\" aloud!\\e", doc.title),
            };
            on_balloon(parse_dialogue(&done_msg));
        }
    });

    initial
}

// ---------------------------------------------------------------------------
// Kindle Cloud Reader Browser Automation (Open -> Detect Login -> OCR -> Read -> Turn Page)
// ---------------------------------------------------------------------------

pub const DEFAULT_KINDLE_URL: &str = "https://read.amazon.co.jp";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KindlePageDirection {
    /// Japanese vertical / right-to-left books (Left Arrow advances to next page).
    Rtl,
    /// Horizontal / left-to-right books (Right Arrow advances to next page).
    Ltr,
}

impl KindlePageDirection {
    pub fn parse(raw: Option<&str>) -> Self {
        match raw.unwrap_or("rtl").trim().to_ascii_lowercase().as_str() {
            "ltr" | "right" | "horizontal" | "横" | "横書き" => KindlePageDirection::Ltr,
            _ => KindlePageDirection::Rtl,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            KindlePageDirection::Rtl => "rtl",
            KindlePageDirection::Ltr => "ltr",
        }
    }
}

#[derive(Debug, Clone)]
pub struct KindleSessionConfig {
    pub kindle_url: String,
    pub direction: KindlePageDirection,
    pub max_pages: usize,
    pub page_turn_delay_ms: u64,
    pub preset: NarratorPreset,
    pub speaker_id: Option<i64>,
    pub open_browser: bool,
    pub dry_run: bool,
}

impl Default for KindleSessionConfig {
    fn default() -> Self {
        Self {
            kindle_url: DEFAULT_KINDLE_URL.to_string(),
            direction: KindlePageDirection::Rtl,
            max_pages: 50,
            page_turn_delay_ms: 1300,
            preset: NarratorPreset::Auto,
            speaker_id: None,
            open_browser: true,
            dry_run: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KindleTabState {
    Ready {
        browser: String,
        url: String,
        bounds: Option<(i32, i32, i32, i32)>,
    },
    Library {
        browser: String,
        url: String,
        bounds: Option<(i32, i32, i32, i32)>,
    },
    NeedsLogin {
        browser: String,
        url: String,
    },
    NotFound,
}

/// Strictly validate that a Kindle URL points only to official Amazon Kindle Cloud Reader hosts.
pub fn validate_kindle_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let candidate = if trimmed.is_empty() {
        DEFAULT_KINDLE_URL
    } else {
        trimmed
    };
    let parsed = Url::parse(candidate).map_err(|e| format!("無効なKindle URL: {e}"))?;
    if parsed.scheme() != "https" {
        return Err("Kindle URL は https:// のみ許可されています。".to_string());
    }
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    let allowed = host == "read.amazon.co.jp"
        || host == "read.amazon.com"
        || host == "read.amazon.co.uk"
        || host == "read.amazon.de"
        || host == "read.amazon.fr"
        || host == "read.amazon.ca"
        || host == "read.amazon.com.au";
    if !allowed {
        return Err(format!(
            "許可されていないホストです（read.amazon.* のみ許可）: {host}"
        ));
    }
    Ok(parsed.to_string())
}

/// Classify a detected browser tab URL into Ready (open book) / Library / NeedsLogin / NotFound.
pub fn classify_kindle_tab_url(browser: &str, url: &str, bounds: Option<(i32, i32, i32, i32)>) -> KindleTabState {
    let low = url.to_ascii_lowercase();
    if low.contains("amazon.")
        && (low.contains("/ap/signin")
            || low.contains("/ap/mfa")
            || low.contains("/ap/cvf")
            || low.contains("openid.ns"))
    {
        return KindleTabState::NeedsLogin {
            browser: browser.to_string(),
            url: url.to_string(),
        };
    }
    if low.contains("read.amazon.") {
        if low.contains("/kindle-library") || low.contains("landing") {
            return KindleTabState::Library {
                browser: browser.to_string(),
                url: url.to_string(),
                bounds,
            };
        }
        return KindleTabState::Ready {
            browser: browser.to_string(),
            url: url.to_string(),
            bounds,
        };
    }
    KindleTabState::NotFound
}

/// Reflow wrapped physical Kindle OCR lines into complete sentences/paragraphs
/// so vertical column wraps do not chop sentences or dialogues in half.
pub fn reflow_kindle_ocr_lines(cleaned: &str) -> String {
    let mut paragraphs: Vec<String> = Vec::new();
    let mut buf = String::new();
    let mut in_jp_quote = false;
    let mut in_corner_quote = false;

    for raw_line in cleaned.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let starts_new_block = line.starts_with('「')
            || line.starts_with('『')
            || line.starts_with('（')
            || line.starts_with('#')
            || (line.starts_with('第')
                && (line.contains('話') || line.contains('章'))
                && line.chars().count() <= 40);

        if buf.is_empty() {
            buf.push_str(line);
        } else {
            let last_ch = buf.chars().last().unwrap_or(' ');
            let ends_sentence = matches!(
                last_ch,
                '。' | '！' | '？' | '!' | '?' | '」' | '』' | '”' | '）' | '.'
            );
            let should_break =
                (!in_jp_quote && !in_corner_quote && (ends_sentence || starts_new_block))
                    || starts_new_block;
            if should_break {
                if starts_new_block {
                    // Guard against an OCR-dropped closing bracket gluing the rest of the page together
                    in_jp_quote = false;
                    in_corner_quote = false;
                }
                paragraphs.push(std::mem::take(&mut buf));
                buf.push_str(line);
            } else {
                let first_ch = line.chars().next().unwrap_or(' ');
                if last_ch.is_ascii_alphanumeric() && first_ch.is_ascii_alphanumeric() {
                    buf.push(' ');
                }
                buf.push_str(line);
            }
        }

        for ch in line.chars() {
            match ch {
                '「' => in_jp_quote = true,
                '」' => in_jp_quote = false,
                '『' => in_corner_quote = true,
                '』' => in_corner_quote = false,
                _ => {}
            }
        }
    }
    if !buf.is_empty() {
        paragraphs.push(buf);
    }
    paragraphs.join("\n")
}

/// Strip Kindle Cloud Reader UI chrome (progress, location numbers, footer hints) from OCR output
/// and reflow wrapped lines into continuous sentences.
pub fn clean_kindle_ocr_text(raw: &str) -> String {
    static LOC_RE: OnceLock<Regex> = OnceLock::new();
    let loc_re = LOC_RE.get_or_init(|| {
        Regex::new(
            r"(?i)^(位置\s*No\.?\s*\d.*|Location\s*\d.*|Page\s*\d.*|ページ\s*\d.*|章の残り.*|本の中の位置.*|残り時間.*|残りの時間.*|Kindle|\d+\s*/\s*\d+|\d+\s*%|\d+\s*分\s*(未満|残り|で読了)?|\d+\s*mins?\s*(left.*)?)$",
        )
        .unwrap()
    });
    let mut kept = Vec::new();
    for line in raw.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if loc_re.is_match(t) {
            continue;
        }
        if t.chars().count() == 1 && t.chars().all(|c| c.is_ascii_digit() || c.is_ascii_punctuation()) {
            continue;
        }
        let cleaned = clean_text_for_tts(t);
        if !cleaned.is_empty() {
            kept.push(cleaned);
        }
    }
    reflow_kindle_ocr_lines(&kept.join("\n"))
}

/// Open official Kindle Cloud Reader in the user's default browser (uses existing Amazon login).
pub fn open_kindle_in_browser(raw_url: &str, dry_run: bool) -> Result<String, String> {
    let valid = validate_kindle_url(raw_url)?;
    crate::companion_extras::open_validated_browser_url(&valid, dry_run)
}

/// Detect an already-open Kindle tab in the user's running browser (Chrome / Safari) and bring it to front.
/// Pass 1 prioritizes an open book reader tab (`read.amazon.` without `/kindle-library`);
/// Pass 2 falls back to `/kindle-library` or `/ap/signin`.
pub fn find_and_focus_kindle_browser_tab(activate_if_library: bool) -> KindleTabState {
    #[cfg(target_os = "macos")]
    {
        let act_lib = if activate_if_library { "true" } else { "false" };
        let script = format!(
            r#"
set activateLib to {act_lib}
set fallbackHit to ""
if application "Google Chrome" is running then
    try
        tell application "Google Chrome"
            repeat with w in windows
                set tIdx to 0
                repeat with t in tabs of w
                    set tIdx to tIdx + 1
                    set u to URL of t
                    if u contains "read.amazon." and u does not contain "kindle-library" and u does not contain "/ap/signin" then
                        set active tab index of w to tIdx
                        set index of w to 1
                        activate
                        set b to bounds of w
                        return "Google Chrome||" & u & "||" & (item 1 of b) & "," & (item 2 of b) & "," & (item 3 of b) & "," & (item 4 of b)
                    else if fallbackHit is "" and (u contains "read.amazon." or (u contains "amazon." and u contains "/ap/signin")) then
                        set b to bounds of w
                        set fallbackHit to "Google Chrome||" & u & "||" & (item 1 of b) & "," & (item 2 of b) & "," & (item 3 of b) & "," & (item 4 of b)
                        if activateLib then
                            set active tab index of w to tIdx
                            set index of w to 1
                            activate
                        end if
                    end if
                end repeat
            end repeat
        end tell
    end try
end if
if application "Safari" is running then
    try
        tell application "Safari"
            repeat with w in windows
                repeat with t in tabs of w
                    set u to URL of t
                    if u contains "read.amazon." and u does not contain "kindle-library" and u does not contain "/ap/signin" then
                        set current tab of w to t
                        set index of w to 1
                        activate
                        set b to bounds of w
                        return "Safari||" & u & "||" & (item 1 of b) & "," & (item 2 of b) & "," & (item 3 of b) & "," & (item 4 of b)
                    else if fallbackHit is "" and (u contains "read.amazon." or (u contains "amazon." and u contains "/ap/signin")) then
                        set b to bounds of w
                        set fallbackHit to "Safari||" & u & "||" & (item 1 of b) & "," & (item 2 of b) & "," & (item 3 of b) & "," & (item 4 of b)
                        if activateLib then
                            set current tab of w to t
                            set index of w to 1
                            activate
                        end if
                    end if
                end repeat
            end repeat
        end tell
    end try
end if
if fallbackHit is not "" then
    return fallbackHit
end if
return "NOT_FOUND"
"#
        );
        if let Ok(out) = Command::new("osascript").args(["-e", &script]).output() {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !stdout.is_empty() && stdout != "NOT_FOUND" {
                let parts: Vec<&str> = stdout.split("||").collect();
                if parts.len() >= 2 {
                    let bounds = parts.get(2).and_then(|bs| {
                        let nums: Vec<i32> = bs
                            .split(',')
                            .filter_map(|s| s.trim().parse::<i32>().ok())
                            .collect();
                        if nums.len() == 4 {
                            Some((nums[0], nums[1], nums[2], nums[3]))
                        } else {
                            None
                        }
                    });
                    return classify_kindle_tab_url(parts[0], parts[1], bounds);
                }
            }
        }
        KindleTabState::NotFound
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = activate_if_library;
        KindleTabState::NotFound
    }
}

/// Turn one page in the focused Kindle browser window (`Rtl` -> Left Arrow, `Ltr` -> Right Arrow).
/// Strategy 1 (macOS): Execute JavaScript directly inside Chrome/Safari Kindle tab (requires NO Accessibility permission).
/// Strategy 2 (macOS): Fallback to System Events key code 123/124; if denied, opens Privacy > Accessibility directly.
pub fn turn_kindle_page(browser: &str, direction: KindlePageDirection) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let (key_code, key_name, key_num, chevron_sel) = match direction {
            KindlePageDirection::Rtl => (
                123,
                "ArrowLeft",
                37,
                "#kr-chevron-left, button[aria-label*='次のページ'], button[aria-label*='Next'], .kr-chevron-left",
            ),
            KindlePageDirection::Ltr => (
                124,
                "ArrowRight",
                39,
                "#kr-chevron-right, button[aria-label*='次のページ'], button[aria-label*='Next'], .kr-chevron-right",
            ),
        };
        let safe_browser = browser.replace('"', "");

        // Strategy 1: Direct JavaScript page turn in Chrome/Safari (zero Accessibility permission needed!)
        // Click chevron only when visible; dispatch keyboard event strictly ONCE (never double-turns).
        let js_payload = format!(
            "(function(){{var els=document.querySelectorAll(\"{chevron_sel}\");for(var i=0;i<els.length;i++){{var el=els[i];var st=window.getComputedStyle(el);if(el.offsetParent!==null&&st.visibility!==\"hidden\"&&st.display!==\"none\"){{el.click();return \"CLICKED\";}}}}var ev=new KeyboardEvent(\"keydown\",{{key:\"{key_name}\",code:\"{key_name}\",keyCode:{key_num},which:{key_num},bubbles:true,cancelable:true}});var target=(document.activeElement&&document.activeElement!==document.body)?document.activeElement:document;target.dispatchEvent(ev);return \"KEY_DISPATCHED\";}})();"
        );
        let js_escaped = js_payload.replace('\\', "\\\\").replace('"', "\\\"");
        let js_script = if safe_browser == "Safari" {
            format!(
                "tell application \"Safari\"\nactivate\ndo JavaScript \"{js_escaped}\" in current tab of window 1\nend tell"
            )
        } else {
            format!(
                "tell application \"{safe_browser}\"\nactivate\nexecute active tab of window 1 javascript \"{js_escaped}\"\nend tell"
            )
        };
        if let Ok(out) = Command::new("osascript").args(["-e", &js_script]).output() {
            if out.status.success() {
                return Ok(());
            }
        }

        // Strategy 2: System Events Arrow key fallback
        let script = format!(
            "tell application \"{safe_browser}\" to activate\ndelay 0.12\ntell application \"System Events\" to key code {key_code}"
        );
        let status = Command::new("osascript")
            .args(["-e", &script])
            .status()
            .map_err(|e| format!("ページ送り実行エラー: {e}"))?;
        if !status.success() {
            // Open the EXACT Privacy > Accessibility pane (not top-level Accessibility!)
            let _ = Command::new("open")
                .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
                .status();
            let browser_hint = if safe_browser == "Safari" {
                "Safari メニュー「開発 > Apple Events からの JavaScript を許可」を ON にするか、"
            } else {
                "Chrome メニュー「表示 > デベロッパー > Apple Events からの JavaScript を許可」を ON にするか、"
            };
            return Err(format!(
                "ページ送りに権限が必要です。一番簡単な方法: {browser_hint}開いた「プライバシーとセキュリティ > アクセシビリティ」下部の「+」から NanikaAi.app を追加してください。"
            ));
        }
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        let _ = browser;
        let key = match direction {
            KindlePageDirection::Rtl => "{LEFT}",
            KindlePageDirection::Ltr => "{RIGHT}",
        };
        let ps = format!(
            "$ws = New-Object -ComObject WScript.Shell; $ws.SendKeys('{key}')"
        );
        let status = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &ps])
            .status()
            .map_err(|e| format!("SendKeys error: {e}"))?;
        if !status.success() {
            return Err("Kindleページ送りに失敗しました。".to_string());
        }
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = browser;
        let key = match direction {
            KindlePageDirection::Rtl => "Left",
            KindlePageDirection::Ltr => "Right",
        };
        let status = Command::new("xdotool")
            .args(["key", key])
            .status()
            .map_err(|e| format!("xdotool error: {e}"))?;
        if !status.success() {
            return Err("xdotool によるページ送りに失敗しました。".to_string());
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn run_macos_vision_ocr(image_path: &Path, direction: KindlePageDirection) -> Result<String, String> {
    let dir_arg = direction.as_str();
    let swift_code = r#"
import Foundation
import Vision
import AppKit

guard CommandLine.arguments.count >= 3 else { exit(2) }
let imgPath = CommandLine.arguments[1]
let dirMode = CommandLine.arguments[2]
guard let img = NSImage(contentsOfFile: imgPath),
      let cg = img.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
    fputs("Failed to load captured image\n", stderr)
    exit(3)
}
let req = VNRecognizeTextRequest()
req.recognitionLevel = .accurate
req.recognitionLanguages = ["ja-JP", "ko-KR", "en-US"]
req.usesLanguageCorrection = true
let handler = VNImageRequestHandler(cgImage: cg, options: [:])
try handler.perform([req])
let obs = req.results ?? []
struct Item { let text: String; let minX: CGFloat; let midX: CGFloat; let midY: CGFloat; let w: CGFloat; let h: CGFloat }
let items: [Item] = obs.compactMap { o in
    guard let top = o.topCandidates(1).first else { return nil }
    let b = o.boundingBox
    return Item(text: top.string, minX: b.minX, midX: b.midX, midY: b.midY, w: b.width, h: b.height)
}
let sorted: [Item]
if dirMode == "rtl" {
    // Vertical Japanese columns: cluster by midX with column-width-aware tolerance right-to-left, then top-to-bottom within each column
    let byX = items.sorted { $0.midX > $1.midX }
    var cols: [[Item]] = []
    for it in byX {
        if var last = cols.last, let anchor = last.first {
            let tol = min(CGFloat(0.018), max(CGFloat(0.008), anchor.w * 0.65))
            if abs(anchor.midX - it.midX) <= tol {
                last.append(it)
                cols[cols.count - 1] = last
                continue
            }
        }
        cols.append([it])
    }
    sorted = cols.flatMap { col in col.sorted { $0.midY > $1.midY } }
} else {
    // Horizontal lines: cluster by midY (tolerance 0.018) top-to-bottom, then left-to-right within each row
    let byY = items.sorted { $0.midY > $1.midY }
    var rows: [[Item]] = []
    for it in byY {
        if var last = rows.last, let anchor = last.first, abs(anchor.midY - it.midY) <= 0.018 {
            last.append(it)
            rows[rows.count - 1] = last
        } else {
            rows.append([it])
        }
    }
    sorted = rows.flatMap { row in row.sorted { $0.minX < $1.minX } }
}
for it in sorted {
    print(it.text)
}
"#;
    let out = Command::new("swift")
        .args(["-e", swift_code, &image_path.to_string_lossy(), dir_arg])
        .output()
        .map_err(|e| format!("Vision OCR起動エラー: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!("Vision OCRエラー: {stderr}"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Detect a clean vertical whitespace gutter near the horizontal center of a landscape
/// 2-page Kindle spread so each page can be OCR'd independently without slicing characters
/// or causing small VLMs to skip columns across wide spreads.
pub fn detect_spread_gutter_x(img: &image::DynamicImage) -> Option<u32> {
    let gray = img.to_luma8();
    let (w, h) = gray.dimensions();
    if w < 640 || h < 240 || w * 10 < h * 11 {
        return None;
    }

    // Estimate page background luminance from top/bottom center margin samples
    let mut bg_samples: Vec<u8> = Vec::with_capacity(128);
    let y_top = (h / 25).min(h - 1);
    let y_bot = h.saturating_sub((h / 25).max(1));
    let step_x = (w / 32).max(1);
    let mut sx = w / 8;
    while sx < w * 7 / 8 {
        bg_samples.push(gray.get_pixel(sx, y_top)[0]);
        bg_samples.push(gray.get_pixel(sx, y_bot)[0]);
        sx += step_x;
    }
    bg_samples.sort_unstable();
    let bg_luma = bg_samples.get(bg_samples.len() / 2).copied().unwrap_or(250);

    let y0 = h / 10;
    let y1 = h * 9 / 10;
    let span_y = y1.saturating_sub(y0).max(1);
    let col_ink_ratio = |x: u32| -> f32 {
        let mut ink = 0u32;
        for y in y0..y1 {
            let lum = gray.get_pixel(x, y)[0];
            if lum.abs_diff(bg_luma) > 28 {
                ink += 1;
            }
        }
        ink as f32 / span_y as f32
    };

    let band_start = w * 42 / 100;
    let band_end = w * 58 / 100;
    let mut best_start = 0u32;
    let mut best_len = 0u32;
    let mut cur_start = 0u32;
    let mut cur_len = 0u32;

    for x in band_start..band_end {
        if col_ink_ratio(x) < 0.005 {
            if cur_len == 0 {
                cur_start = x;
            }
            cur_len += 1;
            if cur_len > best_len {
                best_len = cur_len;
                best_start = cur_start;
            }
        } else {
            cur_len = 0;
        }
    }

    let min_gutter_w = (w / 100).max(12);
    if best_len < min_gutter_w {
        return None;
    }
    let gutter_mid = best_start + best_len / 2;

    // Confirm both left and right halves actually contain ink (real 2-page spread, not 1-page centered)
    let has_ink_in_range = |x_start: u32, x_end: u32| -> bool {
        let step = ((x_end - x_start) / 60).max(1);
        let mut x = x_start;
        while x < x_end {
            if col_ink_ratio(x) >= 0.02 {
                return true;
            }
            x += step;
        }
        false
    };

    let left_ok = has_ink_in_range(w / 20, best_start.saturating_sub(4));
    let right_ok = has_ink_in_range((best_start + best_len + 4).min(w), w * 19 / 20);
    if left_ok && right_ok {
        Some(gutter_mid)
    } else {
        None
    }
}

/// Select the highest-accuracy installed Google Gemma VLM from an Ollama model list.
/// Larger Gemma VLMs (`gemma4:31b`, `gemma4:26b`, `gemma3:27b`) transcribe dense vertical
/// Japanese book pages verbatim without column skipping, whereas tiny `e4b` models can drop columns.
pub fn pick_preferred_kindle_vlm_model(installed: &[String]) -> String {
    const PREFERENCE: &[&str] = &[
        "gemma4:31b",
        "gemma4:26b",
        "gemma4:12b",
        "gemma3:27b",
        "gemma3:12b",
        "gemma4:e4b",
        "gemma4:latest",
        "gemma3:4b",
    ];
    let lower_map: Vec<(String, &String)> = installed
        .iter()
        .map(|m| (m.trim().to_ascii_lowercase(), m))
        .collect();
    for pref in PREFERENCE {
        if let Some((_, exact)) = lower_map
            .iter()
            .find(|(low, _)| low == pref || low.starts_with(&format!("{pref}-")))
        {
            return (*exact).clone();
        }
    }
    "gemma4:e4b".to_string()
}

/// Returns true if the given VLM model name is a compact/small model (e.g., `e4b`, `e2b`, `4b`)
/// that benefits from splitting a dense vertical Japanese page into narrower strips.
pub fn is_small_kindle_vlm_model(model: &str) -> bool {
    let low = model.trim().to_ascii_lowercase();
    low.contains(":e2b")
        || low.contains(":e4b")
        || low.contains(":4b")
        || low.contains("-e4b")
        || low.contains("-e2b")
}

fn select_best_kindle_vlm_model() -> String {
    if let Ok(raw) = std::env::var("NANIKAAI_KINDLE_VLM_MODEL") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Ok(client) = Client::builder()
        .connect_timeout(Duration::from_millis(800))
        .timeout(Duration::from_secs(2))
        .build()
    {
        if let Ok(resp) = client.get("http://127.0.0.1:11434/api/tags").send() {
            if resp.status().is_success() {
                if let Ok(val) = resp.json::<Value>() {
                    if let Some(arr) = val.get("models").and_then(|v| v.as_array()) {
                        let names: Vec<String> = arr
                            .iter()
                            .filter_map(|m| m.get("name").and_then(|n| n.as_str()).map(|s| s.to_string()))
                            .collect();
                        if !names.is_empty() {
                            return pick_preferred_kindle_vlm_model(&names);
                        }
                    }
                }
            }
        }
    }
    "gemma4:e4b".to_string()
}

/// Find a clean vertical whitespace column near the middle of a single vertical Japanese page
/// (`band 35%..65%`) so compact VLMs (`e4b`) can transcribe fewer columns per pass without skipping.
pub fn detect_vertical_strip_split_x(img: &image::DynamicImage) -> Option<u32> {
    let gray = img.to_luma8();
    let (w, h) = gray.dimensions();
    if w < 480 || h < 240 {
        return None;
    }

    let mut bg_samples: Vec<u8> = Vec::with_capacity(64);
    let y_top = (h / 25).min(h - 1);
    let y_bot = h.saturating_sub((h / 25).max(1));
    let step_x = (w / 24).max(1);
    let mut sx = w / 10;
    while sx < w * 9 / 10 {
        bg_samples.push(gray.get_pixel(sx, y_top)[0]);
        bg_samples.push(gray.get_pixel(sx, y_bot)[0]);
        sx += step_x;
    }
    bg_samples.sort_unstable();
    let bg_luma = bg_samples.get(bg_samples.len() / 2).copied().unwrap_or(250);

    let y0 = h / 12;
    let y1 = h * 11 / 12;
    let span_y = y1.saturating_sub(y0).max(1);
    let col_ink_ratio = |x: u32| -> f32 {
        let mut ink = 0u32;
        for y in y0..y1 {
            if gray.get_pixel(x, y)[0].abs_diff(bg_luma) > 28 {
                ink += 1;
            }
        }
        ink as f32 / span_y as f32
    };

    let band_start = w * 35 / 100;
    let band_end = w * 65 / 100;
    let center = w / 2;
    let mut best_mid: Option<(u32, u32, u32)> = None; // (len, dist_from_center, mid)
    let mut cur_start = 0u32;
    let mut cur_len = 0u32;

    for x in band_start..band_end {
        if col_ink_ratio(x) < 0.005 {
            if cur_len == 0 {
                cur_start = x;
            }
            cur_len += 1;
            let mid = cur_start + cur_len / 2;
            let dist = mid.abs_diff(center);
            let better = match best_mid {
                None => true,
                Some((bl, bd, _)) => cur_len > bl + 2 || (cur_len >= bl.saturating_sub(2) && dist < bd),
            };
            if better {
                best_mid = Some((cur_len, dist, mid));
            }
        } else {
            cur_len = 0;
        }
    }

    let (best_len, _, split_x) = best_mid?;
    if best_len < 4 {
        return None;
    }
    let has_ink = |xs: u32, xe: u32| -> bool {
        let step = ((xe - xs) / 40).max(1);
        let mut x = xs;
        while x < xe {
            if col_ink_ratio(x) >= 0.02 {
                return true;
            }
            x += step;
        }
        false
    };
    if has_ink(w / 20, split_x.saturating_sub(2)) && has_ink((split_x + 2).min(w), w * 19 / 20) {
        Some(split_x)
    } else {
        None
    }
}

/// Crop browser toolbar, Kindle top header, footer, and chevron margins from a captured browser
/// window image using safe Retina-aware proportional margins that avoid clipping body text.
pub fn crop_kindle_window_content(
    img: &image::DynamicImage,
    logical_bounds: Option<(i32, i32, i32, i32)>,
) -> image::DynamicImage {
    let (pw, ph) = (img.width(), img.height());
    if pw < 320 || ph < 240 {
        return img.clone();
    }
    let scale = logical_bounds
        .and_then(|(x1, _, x2, _)| {
            let lw = (x2 - x1).max(1) as f32;
            let s = pw as f32 / lw;
            if (0.5..=4.0).contains(&s) {
                Some(s)
            } else {
                None
            }
        })
        .unwrap_or(1.0);

    let top = ((110.0 * scale).round() as u32).min(ph * 12 / 100);
    let bottom = ((56.0 * scale).round() as u32).min(ph * 7 / 100);
    let side = ((24.0 * scale).round() as u32).min(pw * 3 / 100);
    let cw = pw.saturating_sub(side * 2).max(200).min(pw);
    let ch = ph.saturating_sub(top + bottom).max(180).min(ph.saturating_sub(top));
    img.crop_imm(side.min(pw.saturating_sub(cw)), top, cw, ch)
}

/// Transcribe a single Kindle page image using the best installed local Ollama VLM
/// (`gemma4:31b` preferred over `gemma4:e4b`, overridable via `NANIKAAI_KINDLE_VLM_MODEL`).
/// Uses `Lanczos3` crisp scaling (`<= 1600px`), JPEG quality 92, greedy decoding (`temperature: 0.0`),
/// and explicit no-skip instructions.
fn run_local_vlm_kindle_ocr_image_with_model(
    img: &image::DynamicImage,
    direction: KindlePageDirection,
    vlm_model: &str,
) -> Result<String, String> {
    let resized = if img.width() > 1600 || img.height() > 1600 {
        img.resize(1600, 1600, image::imageops::FilterType::Lanczos3)
    } else {
        img.clone()
    };
    let mut jpg_buf = Vec::new();
    let rgb = resized.to_rgb8();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg_buf, 92);
    encoder
        .encode(rgb.as_raw(), rgb.width(), rgb.height(), image::ExtendedColorType::Rgb8)
        .map_err(|e| format!("JPEG変換エラー: {e}"))?;
    let b64 = crate::agent_engine::encode_base64(&jpg_buf);

    let prompt = match direction {
        KindlePageDirection::Rtl => {
            "このKindle縦書きページの本文テキストを、右端の1列目から左端の最終列まで、1列も1文も飛ばさず省略せず、各列は上から下の正しい読む順番で一字一句そのまま書き起こしてください。上部の書名ヘッダーや下部の位置No・ページ数・%・残り時間は書かず、要約や解説も一切付けずに本文のみ出力してください。"
        }
        KindlePageDirection::Ltr => {
            "Transcribe EVERY SINGLE LINE AND SENTENCE of the main book body text in this Kindle page image verbatim from top to bottom without skipping, omitting, or summarizing any line. Exclude headers, book titles at the top, location numbers, percentages, and do not add any commentary."
        }
    };

    let client = Client::builder()
        .connect_timeout(Duration::from_millis(1500))
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| e.to_string())?;
    let payload = json!({
        "model": vlm_model,
        "messages": [{
            "role": "user",
            "content": prompt,
            "images": [b64]
        }],
        "stream": false,
        "think": false,
        "keep_alive": "10m",
        "options": { "temperature": 0.0, "num_ctx": 6144, "num_predict": 2048 }
    });
    let resp = client
        .post("http://127.0.0.1:11434/api/chat")
        .json(&payload)
        .send()
        .map_err(|e| format!("ローカルVLM接続エラー: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("ローカルVLM HTTP {}", resp.status()));
    }
    let data: Value = resp.json().map_err(|e| format!("ローカルVLM JSONエラー: {e}"))?;
    let text = data
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if text.is_empty() {
        return Err("ローカルVLMから本文テキストを取得できませんでした。".to_string());
    }
    Ok(text)
}

fn run_local_vlm_kindle_ocr_single_page(
    page_img: &image::DynamicImage,
    direction: KindlePageDirection,
    vlm_model: &str,
) -> Result<String, String> {
    if direction == KindlePageDirection::Rtl && is_small_kindle_vlm_model(vlm_model) {
        if let Some(split_x) = detect_vertical_strip_split_x(page_img) {
            let (w, h) = (page_img.width(), page_img.height());
            let right_strip = page_img.crop_imm(split_x, 0, w.saturating_sub(split_x), h);
            let left_strip = page_img.crop_imm(0, 0, split_x, h);
            let mut parts = Vec::with_capacity(2);
            for strip in [&right_strip, &left_strip] {
                if let Ok(t) = run_local_vlm_kindle_ocr_image_with_model(strip, direction, vlm_model) {
                    if !t.trim().is_empty() {
                        parts.push(t);
                    }
                }
            }
            if !parts.is_empty() {
                return Ok(parts.join("\n"));
            }
        }
    }
    run_local_vlm_kindle_ocr_image_with_model(page_img, direction, vlm_model)
}

#[cfg(target_os = "macos")]
fn find_kindle_browser_window_id(
    browser: &str,
    bounds: Option<(i32, i32, i32, i32)>,
) -> Option<u32> {
    let swift_code = r#"
import Foundation
import CoreGraphics

guard CommandLine.arguments.count >= 2 else { exit(2) }
let targetOwner = CommandLine.arguments[1]
let targetX = CommandLine.arguments.count >= 6 ? Double(CommandLine.arguments[2]) : nil
let targetY = CommandLine.arguments.count >= 6 ? Double(CommandLine.arguments[3]) : nil
let targetW = CommandLine.arguments.count >= 6 ? Double(CommandLine.arguments[4]) : nil
let targetH = CommandLine.arguments.count >= 6 ? Double(CommandLine.arguments[5]) : nil

let opts: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
guard let list = CGWindowListCopyWindowInfo(opts, kCGNullWindowID) as? [[String: Any]] else { exit(0) }

var bestId: UInt32? = nil
var bestScore: Double = Double.greatestFiniteMagnitude
for w in list {
    guard let owner = w[kCGWindowOwnerName as String] as? String, owner == targetOwner else { continue }
    let layer = (w[kCGWindowLayer as String] as? Int) ?? -1
    if layer != 0 { continue }
    guard let wid = w[kCGWindowNumber as String] as? UInt32,
          let b = w[kCGWindowBounds as String] as? [String: Any],
          let x = b["X"] as? Double,
          let y = b["Y"] as? Double,
          let width = b["Width"] as? Double,
          let height = b["Height"] as? Double,
          width >= 300, height >= 240 else { continue }
    if let tx = targetX, let ty = targetY, let tw = targetW, let th = targetH {
        let score = abs(x - tx) + abs(y - ty) + abs(width - tw) + abs(height - th)
        if score < bestScore {
            bestScore = score
            bestId = wid
        }
    } else {
        bestId = wid
        break
    }
}
if let id = bestId {
    print(id)
}
"#;
    let mut args: Vec<String> = vec!["-e".to_string(), swift_code.to_string(), browser.to_string()];
    if let Some((x1, y1, x2, y2)) = bounds {
        args.push(x1.to_string());
        args.push(y1.to_string());
        args.push((x2 - x1).max(1).to_string());
        args.push((y2 - y1).max(1).to_string());
    }
    let out = Command::new("swift").args(&args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout).trim().parse::<u32>().ok()
}

/// Capture the visible Kindle browser content region into a short-lived temp PNG, split 2-page
/// spreads in reading order BEFORE running OCR (so neither `Ltr` Apple Vision nor `Rtl` VLM
/// interleaves/skips columns across spreads), and delete temp PNGs immediately.
pub fn capture_and_ocr_kindle_page(
    bounds: Option<(i32, i32, i32, i32)>,
    direction: KindlePageDirection,
) -> Result<String, String> {
    capture_and_ocr_kindle_page_for_browser(None, bounds, direction)
}

pub fn capture_and_ocr_kindle_page_for_browser(
    browser: Option<&str>,
    bounds: Option<(i32, i32, i32, i32)>,
    direction: KindlePageDirection,
) -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        let gen = NARRATION_GEN.load(Ordering::SeqCst);
        let tmp_png = std::env::temp_dir().join(format!(
            "nanikaai_kindle_page_{}_{}.png",
            std::process::id(),
            gen
        ));

        // Prefer CGWindowID capture (`-l <wid> -o`) so NanikaAi's always-on-top mascot/balloon
        // NEVER occludes Kindle book text!
        let mut captured_by_window = false;
        if let Some(br) = browser {
            if let Some(wid) = find_kindle_browser_window_id(br, bounds) {
                let status = Command::new("screencapture")
                    .args(["-x", "-o", "-l", &wid.to_string()])
                    .arg(&tmp_png)
                    .status();
                if status.is_ok_and(|s| s.success()) && tmp_png.exists() {
                    captured_by_window = true;
                }
            }
        }

        if !captured_by_window {
            let mut cmd = Command::new("screencapture");
            cmd.arg("-x"); // silent
            if let Some((x1, y1, x2, y2)) = bounds {
                let w = (x2 - x1).max(320);
                let h = (y2 - y1).max(320);
                let top = (h * 12 / 100).min(110);
                let bottom = (h * 7 / 100).min(56);
                let side = (w * 3 / 100).min(24);
                let cx = x1 + side;
                let cy = y1 + top;
                let cw = (w - side * 2).max(240);
                let ch = (h - top - bottom).max(200);
                cmd.args(["-R", &format!("{cx},{cy},{cw},{ch}")]);
            }
            cmd.arg(&tmp_png);
            let status = cmd
                .status()
                .map_err(|e| format!("画面キャプチャ実行エラー: {e}"))?;
            if !status.success() || !tmp_png.exists() {
                let _ = fs::remove_file(&tmp_png);
                let _ = Command::new("open")
                    .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
                    .status();
                return Err(
                    "Kindle画面の取得に失敗しました（プライバシーとセキュリティ > 画面収録 で NanikaAi を許可してください）。"
                        .to_string(),
                );
            }
        }

        let raw_bytes = fs::read(&tmp_png).map_err(|e| {
            let _ = fs::remove_file(&tmp_png);
            format!("OCR画像読込エラー: {e}")
        })?;
        let _ = fs::remove_file(&tmp_png);
        let decoded = image::load_from_memory(&raw_bytes)
            .map_err(|e| format!("画像デコードエラー: {e}"))?;
        let content_img = if captured_by_window {
            crop_kindle_window_content(&decoded, bounds)
        } else {
            decoded
        };

        // Always split 2-page spreads into ordered single pages BEFORE OCR for BOTH Rtl and Ltr!
        let pages: Vec<image::DynamicImage> = if let Some(gutter_x) = detect_spread_gutter_x(&content_img) {
            let (w, h) = (content_img.width(), content_img.height());
            let left_half = content_img.crop_imm(0, 0, gutter_x, h);
            let right_half = content_img.crop_imm(gutter_x, 0, w.saturating_sub(gutter_x), h);
            match direction {
                KindlePageDirection::Rtl => vec![right_half, left_half],
                KindlePageDirection::Ltr => vec![left_half, right_half],
            }
        } else {
            vec![content_img]
        };

        let vlm_model = select_best_kindle_vlm_model();
        let mut page_texts: Vec<String> = Vec::with_capacity(pages.len());
        let mut last_err: Option<String> = None;

        for (pidx, page_img) in pages.iter().enumerate() {
            let half_png = std::env::temp_dir().join(format!(
                "nanikaai_kindle_half_{}_{}_{}.png",
                std::process::id(),
                gen,
                pidx
            ));
            let res = match direction {
                KindlePageDirection::Rtl => {
                    run_local_vlm_kindle_ocr_single_page(page_img, direction, &vlm_model).or_else(
                        |vlm_err| {
                            if page_img.save(&half_png).is_ok() {
                                let vr = run_macos_vision_ocr(&half_png, direction);
                                let _ = fs::remove_file(&half_png);
                                vr.or(Err(vlm_err))
                            } else {
                                Err(vlm_err)
                            }
                        },
                    )
                }
                KindlePageDirection::Ltr => {
                    let vision_res = if page_img.save(&half_png).is_ok() {
                        let vr = run_macos_vision_ocr(&half_png, direction);
                        let _ = fs::remove_file(&half_png);
                        vr
                    } else {
                        Err("half save failed".to_string())
                    };
                    match vision_res {
                        Ok(t) if t.trim().chars().count() >= 12 => Ok(t),
                        _ => run_local_vlm_kindle_ocr_single_page(page_img, direction, &vlm_model),
                    }
                }
            };
            match res {
                Ok(t) if !t.trim().is_empty() => page_texts.push(t),
                Ok(_) => {}
                Err(e) => last_err = Some(e),
            }
        }

        if page_texts.is_empty() {
            return Err(last_err.unwrap_or_else(|| {
                "Kindleページから本文テキストを読み取れませんでした。".to_string()
            }));
        }
        Ok(clean_kindle_ocr_text(&page_texts.join("\n")))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (browser, bounds, direction);
        Err("ブラウザ画面OCR朗読は現在 macOS で対応しています。".to_string())
    }
}

/// Start automated Kindle Cloud Reader narration:
/// 1) Detects logged-in Kindle tab (or opens `https://read.amazon.co.jp` if not open / asks user to log in if on sign-in page)
/// 2) Captures visible page -> local Vision OCR -> AivisSpeech emotional narration with mascot expression sync
/// 3) Turns page automatically (`Left` for RTL vertical books, `Right` for LTR horizontal books) until stopped or end-of-book.
#[allow(clippy::too_many_arguments)]
pub fn start_kindle_narration_async(
    kcfg: KindleSessionConfig,
    voicevox_url: String,
    tts_engine: String,
    fallback_speaker: Option<i64>,
    user_speed: f32,
    user_intonation: f32,
    ui_lang: UiLang,
    on_balloon: Arc<dyn Fn(Vec<DialogueAction>) + Send + Sync>,
    on_status: Option<Arc<dyn Fn(String) + Send + Sync>>,
) -> Result<NarrationStatus, String> {
    let valid_url = validate_kindle_url(&kcfg.kindle_url)?;
    stop_narration();
    let my_gen = NARRATION_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    NARRATION_STOP.store(false, Ordering::SeqCst);

    let max_pages = kcfg.max_pages.clamp(1, 200);
    let delay_ms = kcfg.page_turn_delay_ms.clamp(600, 5000);
    let initial = NarrationStatus {
        active: !kcfg.dry_run,
        paused: false,
        title: "Kindle Cloud Reader".to_string(),
        source_kind: format!("kindle:{}", kcfg.direction.as_str()),
        source_key: "kindle:cloud".to_string(),
        preset: kcfg.preset.as_str().to_string(),
        speaker_name: String::new(),
        current_index: 0,
        total_utterances: max_pages,
        current_emotion: "Neutral".to_string(),
        current_text: valid_url.clone(),
        last_error: String::new(),
    };
    if let Ok(mut st) = status_slot().lock() {
        *st = initial.clone();
    }
    if kcfg.dry_run {
        return Ok(initial);
    }

    std::thread::spawn(move || {
        let stop_label = match ui_lang {
            UiLang::Ko => "⏹ 낭독 중지",
            UiLang::Ja => "⏹ 朗読停止",
            UiLang::En => "⏹ Stop Reading",
        };

        let mut tab = find_and_focus_kindle_browser_tab(true);
        let mut opened_once = false;
        let mut notified_wait = false;
        let wait_start = std::time::Instant::now();

        let (browser, bounds) = loop {
            if NARRATION_STOP.load(Ordering::SeqCst)
                || NARRATION_GEN.load(Ordering::SeqCst) != my_gen
            {
                if let Ok(mut st) = status_slot().lock() {
                    st.active = false;
                }
                return;
            }
            match tab {
                KindleTabState::Ready { browser, bounds, .. } => {
                    if notified_wait {
                        // Give the freshly opened Kindle book page 1.6s to finish rendering
                        let mut w = 0u64;
                        while w < 1600 {
                            if NARRATION_STOP.load(Ordering::SeqCst)
                                || NARRATION_GEN.load(Ordering::SeqCst) != my_gen
                            {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(50));
                            w += 50;
                        }
                    }
                    break (browser, bounds);
                }
                KindleTabState::Library { .. } => {
                    if !notified_wait {
                        notified_wait = true;
                        let msg = match ui_lang {
                            UiLang::Ko => format!("\\0\\s[5]Kindle 라이브러리를 찾았어요! 읽을 책을 클릭해서 열면 자동으로 감정 낭독을 시작할게요…\\n\\q[{stop_label},__narrate_stop__]\\e"),
                            UiLang::Ja => format!("\\0\\s[5]Kindle ライブラリを検出しました！読みたい本を開くと自動で感情朗読を開始しますね…\\n\\q[{stop_label},__narrate_stop__]\\e"),
                            UiLang::En => format!("\\0\\s[5]Found your Kindle Library! Open any book and I'll automatically start reading it aloud…\\n\\q[{stop_label},__narrate_stop__]\\e"),
                        };
                        on_balloon(parse_dialogue(&msg));
                    }
                }
                KindleTabState::NeedsLogin { .. } => {
                    if !notified_wait {
                        notified_wait = true;
                        let msg = match ui_lang {
                            UiLang::Ko => format!("\\0\\s[3]브라우저에서 Amazon 로그인 후 읽을 책을 열어 주세요! 본문이 열리면 자동으로 낭독을 시작할게요…\\n\\q[{stop_label},__narrate_stop__]\\e"),
                            UiLang::Ja => format!("\\0\\s[3]ブラウザで Amazon にログインして読みたい本を開いてくださいね！本が開いたら自動で朗読を開始します…\\n\\q[{stop_label},__narrate_stop__]\\e"),
                            UiLang::En => format!("\\0\\s[3]Please sign in to Amazon and open a book in your browser—I'll start reading automatically once the book opens!\\n\\q[{stop_label},__narrate_stop__]\\e"),
                        };
                        on_balloon(parse_dialogue(&msg));
                    }
                }
                KindleTabState::NotFound => {
                    if kcfg.open_browser && !opened_once {
                        opened_once = true;
                        let _ = open_kindle_in_browser(&valid_url, false);
                    }
                    if !notified_wait {
                        notified_wait = true;
                        let msg = match ui_lang {
                            UiLang::Ko => format!("\\0\\s[5]브라우저에서 Kindle을 열었어요! 읽을 책을 열면 자동으로 감정 낭독을 시작할게요…\\n\\q[{stop_label},__narrate_stop__]\\e"),
                            UiLang::Ja => format!("\\0\\s[5]ブラウザで Kindle を開きました！読みたい本を開くと自動で感情朗読を開始しますね…\\n\\q[{stop_label},__narrate_stop__]\\e"),
                            UiLang::En => format!("\\0\\s[5]Opened Kindle in your browser! Open a book and I'll start reading automatically…\\n\\q[{stop_label},__narrate_stop__]\\e"),
                        };
                        on_balloon(parse_dialogue(&msg));
                    }
                }
            }

            if wait_start.elapsed() >= Duration::from_secs(180) {
                if let Ok(mut st) = status_slot().lock() {
                    st.active = false;
                }
                let msg = match ui_lang {
                    UiLang::Ko => "\\0\\s[3]Kindle 책 열림 대기가 시간 초과되었어요. 책을 연 뒤 다시 시작해 주세요.\\e",
                    UiLang::Ja => "\\0\\s[3]Kindle の本が開くのを待機していましたがタイムアウトしました。本を開いてから再度開始してくださいね。\\e",
                    UiLang::En => "\\0\\s[3]Timed out waiting for a Kindle book to open. Please try again after opening a book.\\e",
                };
                on_balloon(parse_dialogue(msg));
                return;
            }

            let mut w = 0u64;
            while w < 1200 {
                if NARRATION_STOP.load(Ordering::SeqCst)
                    || NARRATION_GEN.load(Ordering::SeqCst) != my_gen
                {
                    return;
                }
                std::thread::sleep(Duration::from_millis(60));
                w += 60;
            }
            tab = find_and_focus_kindle_browser_tab(false);
        };

        let mode_norm = crate::config_store::normalize_tts_engine(&tts_engine);
        let ready = ensure_tts_engine_ready_with_mode_blocking(&voicevox_url, &mode_norm, true);
        let (backend, voices) = if let Some(base_url) = ready.base_url {
            let v = fetch_voices_from_engine(&base_url).unwrap_or_default();
            (NarratorAudioBackend::Http(base_url), v)
        } else if mode_norm == "edge-tts" {
            (NarratorAudioBackend::EdgeTts, ready.voices)
        } else if mode_norm == "os" {
            (NarratorAudioBackend::OsNative, ready.voices)
        } else {
            let err_msg = match ui_lang {
                UiLang::Ko => "AivisSpeech / VOICEVOX 엔진을 찾지 못해 Kindle 낭독을 시작할 수 없어요.",
                UiLang::Ja => "AivisSpeech / VOICEVOX エンジンが見つからないため Kindle 朗読を開始できません。",
                UiLang::En => "AivisSpeech / VOICEVOX engine was not found for Kindle narration.",
            };
            if let Ok(mut st) = status_slot().lock() {
                st.active = false;
                st.last_error = err_msg.to_string();
            }
            on_balloon(parse_dialogue(&format!("\\0\\s[3]{err_msg}\\e")));
            return;
        };

        let mut prev_page_text = String::new();
        let mut same_page_streak = 0usize;

        for page in 1..=max_pages {
            if NARRATION_STOP.load(Ordering::SeqCst) || NARRATION_GEN.load(Ordering::SeqCst) != my_gen {
                break;
            }
            let page_text = match capture_and_ocr_kindle_page_for_browser(
                Some(&browser),
                bounds,
                kcfg.direction,
            ) {
                Ok(t) => t,
                Err(e) => {
                    if let Ok(mut st) = status_slot().lock() {
                        st.active = false;
                        st.last_error = e.clone();
                    }
                    on_balloon(parse_dialogue(&format!("\\0\\s[3]{e}\\e")));
                    return;
                }
            };

            if page_text.trim().is_empty() {
                let msg = match ui_lang {
                    UiLang::Ko => "\\0\\s[3]Kindle 페이지에서 본문 텍스트를 찾지 못했어요. 책 본문 화면이 열려 있는지 확인해 주세요.\\e",
                    UiLang::Ja => "\\0\\s[3]Kindle ページから本文を読み取れませんでした。本の本文ページが開いているか確認してくださいね。\\e",
                    UiLang::En => "\\0\\s[3]Could not read book text from the Kindle page. Make sure a book page is open!\\e",
                };
                on_balloon(parse_dialogue(msg));
                break;
            }

            if page_text == prev_page_text {
                same_page_streak += 1;
                if same_page_streak == 1 {
                    // Slow page-turn render guard: wait once and re-capture before assuming end-of-book
                    let mut w = 0u64;
                    while w < 1200 {
                        if NARRATION_STOP.load(Ordering::SeqCst)
                            || NARRATION_GEN.load(Ordering::SeqCst) != my_gen
                        {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                        w += 50;
                    }
                    continue;
                }
                if same_page_streak >= 2 {
                    let done_msg = match ui_lang {
                        UiLang::Ko => "\\0\\s[5]더 이상 넘어갈 페이지가 없어 Kindle 낭독을 마쳤어요!\\e",
                        UiLang::Ja => "\\0\\s[5]ページが変わらなくなったため、Kindle 朗読を終了しましたよ！\\e",
                        UiLang::En => "\\0\\s[5]Reached the end of the Kindle pages—narration finished!\\e",
                    };
                    on_balloon(parse_dialogue(done_msg));
                    break;
                }
            } else {
                same_page_streak = 0;
                prev_page_text = page_text.clone();
            }

            let utts = build_utterances_from_text(&format!("kindle_p{page}"), &page_text);
            let total_in_page = utts.len();
            for (i, utt) in utts.iter().enumerate() {
                if NARRATION_STOP.load(Ordering::SeqCst)
                    || NARRATION_GEN.load(Ordering::SeqCst) != my_gen
                {
                    break;
                }
                let (speaker_id, sp_name) = resolve_emotional_speaker_with_override(
                    &voices,
                    kcfg.preset,
                    utt.kind,
                    utt.emotion,
                    kcfg.speaker_id,
                    fallback_speaker,
                )
                .unwrap_or_else(|| {
                    let fallback_lbl = match backend {
                        NarratorAudioBackend::EdgeTts => "Edge TTS (Nanami)".to_string(),
                        _ => "OS Native TTS".to_string(),
                    };
                    (kcfg.speaker_id.or(fallback_speaker).unwrap_or(0), fallback_lbl)
                });
                let prosody =
                    compute_emotional_prosody(utt, kcfg.preset, user_speed, user_intonation);

                if let Ok(mut st) = status_slot().lock() {
                    st.active = true;
                    st.speaker_name = sp_name;
                    st.current_index = page;
                    st.total_utterances = max_pages;
                    st.current_emotion = utt.emotion.as_str().to_string();
                    st.current_text = utt.text.clone();
                }
                if let Some(ref cb) = on_status {
                    cb(format!(
                        "📚 Kindle P.{page} [{}/{} · {}]",
                        i + 1,
                        total_in_page,
                        utt.emotion.label(ui_lang)
                    ));
                }

                let preview: String = utt.text.chars().take(90).collect();
                let surf = utt.emotion.sakura_surface();
                let emo_lbl = utt.emotion.label(ui_lang);
                let script = format!(
                    "\\0\\s[{surf}]\\_q📚 Kindle P.{page} [{}/{} · {emo_lbl}]\\n{preview}\\n\\q[{stop_label},__narrate_stop__]\\_q\\e",
                    i + 1,
                    total_in_page
                );
                on_balloon(parse_dialogue(&script));

                match &backend {
                    NarratorAudioBackend::Http(base_url) => {
                        let speak_segments: Vec<String> = match synthesize_emotional_wav_with_retry(
                            base_url, speaker_id, &utt.text, &prosody, my_gen,
                        ) {
                            Ok(wav) => {
                                if NARRATION_STOP.load(Ordering::SeqCst)
                                    || NARRATION_GEN.load(Ordering::SeqCst) != my_gen
                                {
                                    break;
                                }
                                let tmp_wav = std::env::temp_dir().join(format!(
                                    "nanikaai_kindle_{}_{}.wav",
                                    std::process::id(),
                                    my_gen
                                ));
                                if fs::write(&tmp_wav, &wav).is_ok() {
                                    let _ = play_wav_interruptible(&tmp_wav, my_gen);
                                    let _ = fs::remove_file(&tmp_wav);
                                }
                                Vec::new()
                            }
                            Err(e) => {
                                if let Ok(mut st) = status_slot().lock() {
                                    st.last_error = e;
                                }
                                // Fallback 1: retry once with fallback_speaker if different
                                let mut recovered = false;
                                if let Some(fb_sp) = fallback_speaker {
                                    if fb_sp != speaker_id {
                                        if let Ok(wav) = synthesize_emotional_wav_with_retry(
                                            base_url, fb_sp, &utt.text, &prosody, my_gen,
                                        ) {
                                            let tmp_wav = std::env::temp_dir().join(format!(
                                                "nanikaai_kindle_{}_{}.wav",
                                                std::process::id(),
                                                my_gen
                                            ));
                                            if fs::write(&tmp_wav, &wav).is_ok() {
                                                let _ = play_wav_interruptible(&tmp_wav, my_gen);
                                                let _ = fs::remove_file(&tmp_wav);
                                                recovered = true;
                                            }
                                        }
                                    }
                                }
                                // Fallback 2: split long failing utterance into smaller clauses so we never silently skip
                                if !recovered && utt.text.chars().count() > 36 {
                                    let half_max = (utt.text.chars().count() / 2).max(20);
                                    split_unpunctuated_chunk(&utt.text, half_max)
                                } else {
                                    Vec::new()
                                }
                            }
                        };
                        for seg in speak_segments {
                            if NARRATION_STOP.load(Ordering::SeqCst)
                                || NARRATION_GEN.load(Ordering::SeqCst) != my_gen
                            {
                                break;
                            }
                            if let Ok(wav) = synthesize_emotional_wav_with_retry(
                                base_url, speaker_id, &seg, &prosody, my_gen,
                            ) {
                                let tmp_wav = std::env::temp_dir().join(format!(
                                    "nanikaai_kindle_{}_{}.wav",
                                    std::process::id(),
                                    my_gen
                                ));
                                if fs::write(&tmp_wav, &wav).is_ok() {
                                    let _ = play_wav_interruptible(&tmp_wav, my_gen);
                                    let _ = fs::remove_file(&tmp_wav);
                                }
                            }
                        }
                    }
                    NarratorAudioBackend::EdgeTts | NarratorAudioBackend::OsNative => {
                        speak_utterance_non_http(
                            &backend,
                            speaker_id,
                            &utt.text,
                            prosody.speed_scale as f32,
                            my_gen,
                        );
                    }
                }

                let mut waited = 0u64;
                while waited < utt.pause_after_ms {
                    if NARRATION_STOP.load(Ordering::SeqCst)
                        || NARRATION_GEN.load(Ordering::SeqCst) != my_gen
                    {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(45));
                    waited += 45;
                }
            }

            if NARRATION_STOP.load(Ordering::SeqCst)
                || NARRATION_GEN.load(Ordering::SeqCst) != my_gen
                || page >= max_pages
            {
                break;
            }

            if let Err(e) = turn_kindle_page(&browser, kcfg.direction) {
                if let Ok(mut st) = status_slot().lock() {
                    st.active = false;
                    st.last_error = e.clone();
                }
                on_balloon(parse_dialogue(&format!("\\0\\s[3]{e}\\e")));
                break;
            }

            let mut waited = 0u64;
            while waited < delay_ms {
                if NARRATION_STOP.load(Ordering::SeqCst)
                    || NARRATION_GEN.load(Ordering::SeqCst) != my_gen
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
                waited += 50;
            }
        }

        if let Ok(mut st) = status_slot().lock() {
            if NARRATION_GEN.load(Ordering::SeqCst) == my_gen {
                st.active = false;
            }
        }
    });

    Ok(initial)
}

#[cfg(test)]
mod bookmark_transport_tests {
    use super::*;

    #[test]
    fn bookmark_persistence_dirty_skip_and_cap() {
        let dir = std::env::temp_dir().join(format!(
            "nanikaai_narr_bm_unit_{}",
            std::process::id()
        ));
        let path = dir.join("narration_bookmarks.json");
        let _ = fs::remove_dir_all(&dir);

        let mut list = Vec::new();
        for i in 0..55 {
            list.push(NarrationBookmark {
                source_key: format!("text:Book{i}"),
                title: format!("Book {i}"),
                source_kind: "epub".to_string(),
                utterance_index: i,
                total_utterances: 100,
                snippet: "sample".to_string(),
                updated_at: "2026-12-10 23:00".to_string(),
            });
        }
        list.truncate(MAX_NARRATION_BOOKMARKS);
        let w1 = save_bookmarks_to_path(&path, &list).expect("first write");
        assert!(w1);
        let w2 = save_bookmarks_to_path(&path, &list).expect("second write");
        assert!(!w2, "identical bookmark payload should skip disk I/O");
        let loaded = load_bookmarks_from_path(&path);
        assert_eq!(loaded.len(), MAX_NARRATION_BOOKMARKS);
        assert_eq!(loaded[0].source_key, "text:Book0");

        let k1 = narration_source_key(Some(Path::new("novel.epub")), "Novel");
        let k2 = narration_source_key(Some(Path::new("novel.epub")), "Novel");
        assert_eq!(k1, k2);
        assert!(k1.starts_with("file:novel.epub:"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn transport_pause_resume_and_skip_clamp() {
        stop_narration();
        if let Ok(mut st) = status_slot().lock() {
            st.active = true;
            st.paused = false;
            st.current_index = 2;
            st.total_utterances = 5;
            st.source_key = String::new();
        }
        let p = pause_narration();
        assert!(p.paused);
        let r = toggle_pause_narration();
        assert!(!r.paused);
        let fwd = skip_narration(2);
        assert_eq!(fwd.current_index, 4);
        let back = skip_narration(-10);
        assert_eq!(back.current_index, 1);
        stop_narration();
    }
}
