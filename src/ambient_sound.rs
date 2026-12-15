use crate::i18n::UiLang;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::f32::consts::PI;
use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Duration;

pub const AMBIENT_SAMPLE_RATE: u32 = 22_050;
pub const AMBIENT_LOOP_SECONDS: f32 = 4.0;
pub const DEFAULT_AMBIENT_VOLUME: f32 = 0.35;
pub const MIN_AMBIENT_VOLUME: f32 = 0.05;
pub const MAX_AMBIENT_VOLUME: f32 = 1.0;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AmbientPreset {
    Rain,
    Fireplace,
    BrownNoise,
    LofiDrone,
}

impl AmbientPreset {
    pub const ALL: [AmbientPreset; 4] = [
        AmbientPreset::Rain,
        AmbientPreset::Fireplace,
        AmbientPreset::BrownNoise,
        AmbientPreset::LofiDrone,
    ];

    pub fn id(self) -> &'static str {
        match self {
            AmbientPreset::Rain => "rain",
            AmbientPreset::Fireplace => "fireplace",
            AmbientPreset::BrownNoise => "brown_noise",
            AmbientPreset::LofiDrone => "lofi_drone",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "rain" | "rainy" | "雨" | "빗소리" => Some(AmbientPreset::Rain),
            "fireplace" | "fire" | "hearth" | "焚き火" | "모닥불" => Some(AmbientPreset::Fireplace),
            "brown_noise" | "brown" | "brownian" | "focus_noise" | "ブラウンノイズ" | "브라운" => {
                Some(AmbientPreset::BrownNoise)
            }
            "lofi_drone" | "lofi" | "drone" | "pad" | "ロファイ" | "로파이" => {
                Some(AmbientPreset::LofiDrone)
            }
            _ => None,
        }
    }

    pub fn label(self, lang: UiLang) -> &'static str {
        match (self, lang) {
            (AmbientPreset::Rain, UiLang::Ja) => "🌧 雨音",
            (AmbientPreset::Rain, UiLang::Ko) => "🌧 빗소리",
            (AmbientPreset::Rain, UiLang::En) => "🌧 Rain",
            (AmbientPreset::Fireplace, UiLang::Ja) => "🔥 焚き火",
            (AmbientPreset::Fireplace, UiLang::Ko) => "🔥 모닥불",
            (AmbientPreset::Fireplace, UiLang::En) => "🔥 Fireplace",
            (AmbientPreset::BrownNoise, UiLang::Ja) => "🌊 ブラウンノイズ",
            (AmbientPreset::BrownNoise, UiLang::Ko) => "🌊 브라운 노이즈",
            (AmbientPreset::BrownNoise, UiLang::En) => "🌊 Brown Noise",
            (AmbientPreset::LofiDrone, UiLang::Ja) => "🎹 ロファイドローン",
            (AmbientPreset::LofiDrone, UiLang::Ko) => "🎹 로파이 드론",
            (AmbientPreset::LofiDrone, UiLang::En) => "🎹 Lo-Fi Drone",
        }
    }

    pub fn next(self) -> Self {
        match self {
            AmbientPreset::Rain => AmbientPreset::Fireplace,
            AmbientPreset::Fireplace => AmbientPreset::BrownNoise,
            AmbientPreset::BrownNoise => AmbientPreset::LofiDrone,
            AmbientPreset::LofiDrone => AmbientPreset::Rain,
        }
    }
}

pub fn clamp_ambient_volume(v: f32) -> f32 {
    if !v.is_finite() {
        DEFAULT_AMBIENT_VOLUME
    } else {
        v.clamp(MIN_AMBIENT_VOLUME, MAX_AMBIENT_VOLUME)
    }
}

pub fn normalize_ambient_preset(raw: &str) -> String {
    AmbientPreset::parse(raw)
        .unwrap_or(AmbientPreset::Rain)
        .id()
        .to_string()
}

pub fn is_valid_ambient_preset(raw: &str) -> bool {
    AmbientPreset::parse(raw).is_some()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AmbientStatus {
    pub playing: bool,
    pub preset: String,
    pub volume: f32,
    pub sync_pomodoro: bool,
    pub dry_run: bool,
}

impl Default for AmbientStatus {
    fn default() -> Self {
        Self {
            playing: false,
            preset: AmbientPreset::Rain.id().to_string(),
            volume: DEFAULT_AMBIENT_VOLUME,
            sync_pomodoro: false,
            dry_run: false,
        }
    }
}

/// Deterministic xorshift64 PRNG for zero-dependency procedural audio synthesis.
struct XorShift64(u64);

impl XorShift64 {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9e37_79b9_7f4a_7c15 } else { seed })
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Uniform float in [-1.0, 1.0].
    fn next_bipolar(&mut self) -> f32 {
        let u = (self.next_u64() >> 40) as f32 / ((1u32 << 24) as f32);
        u * 2.0 - 1.0
    }

    /// Uniform float in [0.0, 1.0).
    fn next_unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / ((1u32 << 24) as f32)
    }
}

/// Synthesize seamless crossfaded mono floating-point samples in [-1.0, 1.0].
pub fn synthesize_ambient_samples(
    preset: AmbientPreset,
    duration_sec: f32,
    volume: f32,
) -> Vec<f32> {
    let sr = AMBIENT_SAMPLE_RATE as f32;
    let clamped_dur = duration_sec.clamp(0.25, 10.0);
    let vol = clamp_ambient_volume(volume);
    let main_len = (clamped_dur * sr).round().max(256.0) as usize;
    let fade_len = ((0.35 * sr).round() as usize).min(main_len / 3).max(32);
    let total_len = main_len + fade_len;

    let mut raw = vec![0.0_f32; total_len];
    match preset {
        AmbientPreset::Rain => {
            let mut rng = XorShift64::new(0x5241_494e_2026_0001);
            let mut b0 = 0.0_f32;
            let mut b1 = 0.0_f32;
            let mut b2 = 0.0_f32;
            let mut lp = 0.0_f32;
            let mut drop_env = 0.0_f32;
            let mut drop_phase = 0.0_f32;
            let mut drop_freq = 1200.0_f32;
            for (i, slot) in raw.iter_mut().enumerate() {
                let w = rng.next_bipolar();
                // 3-stage Paul Kellet style pink approximation for natural rain texture
                b0 = 0.997 * b0 + w * 0.029;
                b1 = 0.985 * b1 + w * 0.032;
                b2 = 0.950 * b2 + w * 0.048;
                let pink = (b0 + b1 + b2 + w * 0.06) * 0.42;
                lp = lp * 0.62 + pink * 0.38;

                // Subtle slow wind/rain swell
                let t = i as f32 / sr;
                let swell = 0.85 + 0.15 * (2.0 * PI * 0.25 * t).sin();

                // Occasional gentle raindrop ping
                if drop_env < 0.002 && rng.next_unit() < 0.00075 {
                    drop_env = 0.14 + 0.10 * rng.next_unit();
                    drop_freq = 900.0 + 1300.0 * rng.next_unit();
                    drop_phase = 0.0;
                }
                let drop = if drop_env > 0.001 {
                    drop_phase += 2.0 * PI * drop_freq / sr;
                    let s = drop_phase.sin() * drop_env;
                    drop_env *= 0.991;
                    s
                } else {
                    0.0
                };
                *slot = (lp * swell + drop) * 0.95;
            }
        }
        AmbientPreset::Fireplace => {
            let mut rng = XorShift64::new(0x4649_5245_2026_0002);
            let mut rumble = 0.0_f32;
            let mut warm = 0.0_f32;
            let mut crackle = 0.0_f32;
            for (i, slot) in raw.iter_mut().enumerate() {
                let w = rng.next_bipolar();
                // Warm low-frequency hearth bed
                rumble = (rumble * 0.982 + w * 0.045).clamp(-1.0, 1.0);
                warm = warm * 0.92 + rumble * 0.08;
                let t = i as f32 / sr;
                let flicker = 0.78 + 0.22 * (2.0 * PI * 0.5 * t).sin();

                // Occasional crisp ember crackle burst
                if crackle.abs() < 0.01 && rng.next_unit() < 0.00055 {
                    crackle = (0.35 + 0.35 * rng.next_unit()) * if rng.next_unit() > 0.5 { 1.0 } else { -1.0 };
                }
                let snap = crackle * (0.6 + 0.4 * w);
                crackle *= 0.945;
                *slot = (warm * 2.1 * flicker + snap * 0.55).clamp(-0.95, 0.95);
            }
        }
        AmbientPreset::BrownNoise => {
            let mut rng = XorShift64::new(0x4252_4f57_2026_0003);
            let mut state = 0.0_f32;
            let mut dc = 0.0_f32;
            for slot in &mut raw {
                let w = rng.next_bipolar();
                state = (state + w * 0.045).clamp(-1.0, 1.0);
                // Gentle leaky integrator / DC blocker
                dc = dc * 0.995 + state * 0.005;
                *slot = ((state - dc) * 0.85).clamp(-0.95, 0.95);
            }
        }
        AmbientPreset::LofiDrone => {
            let mut rng = XorShift64::new(0x4c4f_4649_2026_0004);
            let mut air = 0.0_f32;
            // Warm Cmaj9 chord harmonics tuned so 4.0s loop is integer-cycle aligned (0.25 Hz base)
            let freqs = [131.0_f32, 196.5, 247.0, 294.0];
            let amps = [0.34_f32, 0.24, 0.16, 0.12];
            for (i, slot) in raw.iter_mut().enumerate() {
                let t = i as f32 / sr;
                let breath = 0.78 + 0.22 * (2.0 * PI * 0.25 * t).sin();
                let mut chord = 0.0_f32;
                for (f, a) in freqs.iter().zip(amps.iter()) {
                    chord += (2.0 * PI * f * t).sin() * a;
                }
                // Subtle warm tape breath
                let w = rng.next_bipolar();
                air = air * 0.88 + w * 0.12;
                *slot = (chord * breath * 0.62 + air * 0.035).clamp(-0.92, 0.92);
            }
        }
    }

    // Cosine crossfade tail into head in-place so loop boundary is click-free (50% less transient RAM)
    for i in 0..fade_len {
        let u = (i as f32) / (fade_len as f32);
        let fade_in = 0.5 - 0.5 * (PI * u).cos();
        let fade_out = 1.0 - fade_in;
        raw[i] = raw[i] * fade_in + raw[main_len + i] * fade_out;
    }
    raw.truncate(main_len);

    // Apply master volume and soft limit
    for s in &mut raw {
        *s = (*s * vol).clamp(-0.92, 0.92);
    }
    raw
}

/// Encode mono 16-bit PCM WAV bytes (100% Safe Rust, zero external crates).
pub fn synthesize_ambient_wav(
    preset: AmbientPreset,
    duration_sec: f32,
    volume: f32,
) -> Vec<u8> {
    let samples = synthesize_ambient_samples(preset, duration_sec, volume);
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36u32.saturating_add(data_bytes);
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);

    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    wav.extend_from_slice(&1u16.to_le_bytes()); // Mono
    wav.extend_from_slice(&AMBIENT_SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(AMBIENT_SAMPLE_RATE * 2).to_le_bytes()); // ByteRate
    wav.extend_from_slice(&2u16.to_le_bytes()); // BlockAlign
    wav.extend_from_slice(&16u16.to_le_bytes()); // BitsPerSample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());

    for s in samples {
        let q = (s * 32767.0).round().clamp(-32767.0, 32767.0) as i16;
        wav.extend_from_slice(&q.to_le_bytes());
    }
    wav
}

const MAX_CACHED_AMBIENT_WAVS: usize = 8;

fn ambient_cache_wav_path(preset: AmbientPreset, volume: f32) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("nanikaai_ambient");
    fs::create_dir_all(&dir).map_err(|e| format!("create ambient temp dir: {e}"))?;
    let pct = (clamp_ambient_volume(volume) * 100.0).round() as u32;
    let path = dir.join(format!("ambient_{}_v{pct}.wav", preset.id()));
    let expected_len = 44u64 + ((AMBIENT_LOOP_SECONDS * AMBIENT_SAMPLE_RATE as f32).round() as u64) * 2;
    if fs::metadata(&path).map(|m| m.len() == expected_len).unwrap_or(false) {
        return Ok(path);
    }
    // Bound temp disk cache to MAX_CACHED_AMBIENT_WAVS files (<= ~1.4 MB)
    if let Ok(entries) = fs::read_dir(&dir) {
        let mut wavs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("wav"))
            .collect();
        if wavs.len() >= MAX_CACHED_AMBIENT_WAVS {
            wavs.sort();
            for stale in wavs.iter().take(wavs.len() + 1 - MAX_CACHED_AMBIENT_WAVS) {
                if stale != &path {
                    let _ = fs::remove_file(stale);
                }
            }
        }
    }
    let wav = synthesize_ambient_wav(preset, AMBIENT_LOOP_SECONDS, volume);
    let tmp = dir.join(format!("ambient_{}_v{pct}.wav.tmp", preset.id()));
    fs::write(&tmp, &wav).map_err(|e| format!("write ambient wav: {e}"))?;
    if fs::rename(&tmp, &path).is_err() {
        let _ = fs::remove_file(&path);
        fs::rename(&tmp, &path).map_err(|e| format!("rename ambient wav: {e}"))?;
    }
    Ok(path)
}

static AMBIENT_GEN: AtomicU64 = AtomicU64::new(0);
static AMBIENT_STATE: OnceLock<Mutex<AmbientStatus>> = OnceLock::new();
static AMBIENT_CHILD: OnceLock<Mutex<Option<Child>>> = OnceLock::new();

fn state_lock() -> &'static Mutex<AmbientStatus> {
    AMBIENT_STATE.get_or_init(|| Mutex::new(AmbientStatus::default()))
}

fn child_lock() -> &'static Mutex<Option<Child>> {
    AMBIENT_CHILD.get_or_init(|| Mutex::new(None))
}

fn kill_active_child() {
    if let Ok(mut g) = child_lock().lock() {
        if let Some(mut child) = g.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn spawn_wav_player(wav_path: &PathBuf) -> Option<Child> {
    #[cfg(target_os = "macos")]
    {
        return Command::new("afplay")
            .arg(wav_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok();
    }
    #[cfg(target_os = "linux")]
    {
        for (bin, args) in [
            ("paplay", vec![wav_path.to_string_lossy().into_owned()]),
            (
                "aplay",
                vec!["-q".to_string(), wav_path.to_string_lossy().into_owned()],
            ),
        ] {
            if let Ok(child) = Command::new(bin)
                .args(&args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                return Some(child);
            }
        }
        None
    }
    #[cfg(target_os = "windows")]
    {
        let escaped = wav_path.to_string_lossy().replace('\'', "''");
        let cmd = format!(
            "(New-Object Media.SoundPlayer '{escaped}').PlaySync()"
        );
        return Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &cmd])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok();
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = wav_path;
        None
    }
}

pub fn current_ambient_status() -> AmbientStatus {
    state_lock()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

pub fn ambient_status_json() -> Value {
    let st = current_ambient_status();
    let presets: Vec<Value> = AmbientPreset::ALL
        .iter()
        .map(|p| {
            json!({
                "id": p.id(),
                "label_ja": p.label(UiLang::Ja),
                "label_ko": p.label(UiLang::Ko),
                "label_en": p.label(UiLang::En),
            })
        })
        .collect();
    json!({
        "playing": st.playing,
        "preset": st.preset,
        "volume": (st.volume * 100.0).round() / 100.0,
        "sync_pomodoro": st.sync_pomodoro,
        "dry_run": st.dry_run,
        "presets": presets,
    })
}

pub fn sync_ambient_preferences(preset: &str, volume: f32, sync_pomodoro: bool) {
    let norm = normalize_ambient_preset(preset);
    let vol = clamp_ambient_volume(volume);
    if let Ok(mut g) = state_lock().lock() {
        g.preset = norm;
        g.volume = vol;
        g.sync_pomodoro = sync_pomodoro;
    }
}

pub fn stop_ambient_sound() -> AmbientStatus {
    AMBIENT_GEN.fetch_add(1, Ordering::SeqCst);
    kill_active_child();
    if let Ok(mut g) = state_lock().lock() {
        g.playing = false;
        g.clone()
    } else {
        AmbientStatus::default()
    }
}

pub fn start_ambient_sound(
    preset_opt: Option<&str>,
    volume_opt: Option<f32>,
    sync_pomodoro_opt: Option<bool>,
    dry_run: bool,
) -> Result<AmbientStatus, String> {
    let prev = current_ambient_status();
    let preset = match preset_opt {
        Some(raw) => AmbientPreset::parse(raw)
            .ok_or_else(|| format!("Invalid ambient preset '{raw}' (expected rain|fireplace|brown_noise|lofi_drone)"))?,
        None => AmbientPreset::parse(&prev.preset).unwrap_or(AmbientPreset::Rain),
    };
    let volume = match volume_opt {
        Some(v) if !v.is_finite() || !(MIN_AMBIENT_VOLUME..=MAX_AMBIENT_VOLUME).contains(&v) => {
            return Err(format!(
                "Invalid ambient volume: must be within {MIN_AMBIENT_VOLUME}..={MAX_AMBIENT_VOLUME}"
            ));
        }
        Some(v) => v,
        None => clamp_ambient_volume(prev.volume),
    };
    let sync_pomo = sync_pomodoro_opt.unwrap_or(prev.sync_pomodoro);

    let my_gen = AMBIENT_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    kill_active_child();

    let next_status = AmbientStatus {
        playing: true,
        preset: preset.id().to_string(),
        volume,
        sync_pomodoro: sync_pomo,
        dry_run,
    };
    if let Ok(mut g) = state_lock().lock() {
        *g = next_status.clone();
    }

    if dry_run {
        // Verify synthesis runs cleanly without spawning any OS audio player
        let _probe = synthesize_ambient_wav(preset, 0.3, volume);
        return Ok(next_status);
    }

    let wav_path = ambient_cache_wav_path(preset, volume)?;
    thread::spawn(move || {
        while AMBIENT_GEN.load(Ordering::SeqCst) == my_gen {
            let Some(child) = spawn_wav_player(&wav_path) else {
                if let Ok(mut g) = state_lock().lock() {
                    if AMBIENT_GEN.load(Ordering::SeqCst) == my_gen {
                        g.playing = false;
                    }
                }
                break;
            };
            if let Ok(mut slot) = child_lock().lock() {
                *slot = Some(child);
            }
            loop {
                if AMBIENT_GEN.load(Ordering::SeqCst) != my_gen {
                    kill_active_child();
                    return;
                }
                let finished = if let Ok(mut slot) = child_lock().lock() {
                    match slot.as_mut() {
                        Some(ch) => matches!(ch.try_wait(), Ok(Some(_)) | Err(_)),
                        None => true,
                    }
                } else {
                    true
                };
                if finished {
                    if let Ok(mut slot) = child_lock().lock() {
                        *slot = None;
                    }
                    break;
                }
                thread::sleep(Duration::from_millis(45));
            }
        }
    });

    Ok(next_status)
}

/// Pure policy helper: decide whether Pomodoro transition should start or stop ambient audio.
pub fn decide_pomodoro_ambient_action(
    sync_pomodoro: bool,
    quiet_mode: bool,
    entering_focus: bool,
    currently_playing: bool,
) -> Option<bool> {
    if quiet_mode {
        return if currently_playing { Some(false) } else { None };
    }
    if !sync_pomodoro {
        return None;
    }
    if entering_focus {
        Some(true)
    } else if currently_playing {
        Some(false)
    } else {
        None
    }
}

pub fn build_ambient_balloon_script(st: &AmbientStatus, lang: UiLang) -> String {
    let preset = AmbientPreset::parse(&st.preset).unwrap_or(AmbientPreset::Rain);
    let vol_pct = (clamp_ambient_volume(st.volume) * 100.0).round() as u32;
    let state_txt = match (st.playing, lang) {
        (true, UiLang::Ja) => "▶ 再生中",
        (false, UiLang::Ja) => "⏹ 停止中",
        (true, UiLang::Ko) => "▶ 재생 중",
        (false, UiLang::Ko) => "⏹ 정지됨",
        (true, UiLang::En) => "▶ Playing",
        (false, UiLang::En) => "⏹ Stopped",
    };
    let sync_txt = match (st.sync_pomodoro, lang) {
        (true, UiLang::Ja) => "ON",
        (false, UiLang::Ja) => "OFF",
        (true, UiLang::Ko) => "ON",
        (false, UiLang::Ko) => "OFF",
        (true, UiLang::En) => "ON",
        (false, UiLang::En) => "OFF",
    };
    let header = match lang {
        UiLang::Ja => format!(
            "🎧 集中環境音ミキサー ({state_txt})\\n現在: {} · 音量 {vol_pct}% · ポモドーロ連動: {sync_txt}",
            preset.label(lang)
        ),
        UiLang::Ko => format!(
            "🎧 집중 환경음 믹서 ({state_txt})\\n현재: {} · 음량 {vol_pct}% · 포모도로 연동: {sync_txt}",
            preset.label(lang)
        ),
        UiLang::En => format!(
            "🎧 Ambient Focus Mixer ({state_txt})\\nCurrent: {} · Volume {vol_pct}% · Pomodoro Sync: {sync_txt}",
            preset.label(lang)
        ),
    };
    let play_stop_btn = match (st.playing, lang) {
        (true, UiLang::Ja) => "\\q[⏹ 停止,__ambient_stop__]",
        (false, UiLang::Ja) => "\\q[▶ 再生,__ambient_start__]",
        (true, UiLang::Ko) => "\\q[⏹ 정지,__ambient_stop__]",
        (false, UiLang::Ko) => "\\q[▶ 재생,__ambient_start__]",
        (true, UiLang::En) => "\\q[⏹ Stop,__ambient_stop__]",
        (false, UiLang::En) => "\\q[▶ Play,__ambient_start__]",
    };
    let sync_btn = match lang {
        UiLang::Ja => format!("\\q[🍅 ポモドーロ連動: {sync_txt},__ambient_toggle_sync__]"),
        UiLang::Ko => format!("\\q[🍅 포모도로 연동: {sync_txt},__ambient_toggle_sync__]"),
        UiLang::En => format!("\\q[🍅 Pomodoro Sync: {sync_txt},__ambient_toggle_sync__]"),
    };
    format!(
        "\\_q\\0\\s[0]{header}\\n\
         \\q[{r},__ambient_preset_rain__] \\q[{f},__ambient_preset_fireplace__]\\n\
         \\q[{b},__ambient_preset_brown_noise__] \\q[{l},__ambient_preset_lofi_drone__]\\n\
         {play_stop_btn} \\q[🔉 -15%,__ambient_vol_down__] \\q[🔊 +15%,__ambient_vol_up__]\\n\
         {sync_btn}\\_q\\e",
        r = AmbientPreset::Rain.label(lang),
        f = AmbientPreset::Fireplace.label(lang),
        b = AmbientPreset::BrownNoise.label(lang),
        l = AmbientPreset::LofiDrone.label(lang),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_wav_synthesis_all_presets_non_silent_and_valid_riff() {
        let mut rms_list = Vec::new();
        for preset in AmbientPreset::ALL {
            let wav = synthesize_ambient_wav(preset, 0.5, 0.45);
            assert!(wav.len() > 44);
            assert_eq!(&wav[0..4], b"RIFF");
            assert_eq!(&wav[8..12], b"WAVE");
            assert_eq!(&wav[12..16], b"fmt ");
            assert_eq!(&wav[36..40], b"data");

            let samples = synthesize_ambient_samples(preset, 0.5, 0.45);
            let peak = samples.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
            let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
            assert!(peak > 0.01 && peak <= 0.92, "{preset:?} peak out of range: {peak}");
            assert!(rms > 0.004, "{preset:?} rms too low: {rms}");
            rms_list.push((preset.id(), rms));
        }
        // Volume scaling must strictly increase loudness
        let low = synthesize_ambient_samples(AmbientPreset::BrownNoise, 0.5, 0.15);
        let high = synthesize_ambient_samples(AmbientPreset::BrownNoise, 0.5, 0.80);
        let rms_low = (low.iter().map(|s| s * s).sum::<f32>() / low.len() as f32).sqrt();
        let rms_high = (high.iter().map(|s| s * s).sum::<f32>() / high.len() as f32).sqrt();
        assert!(rms_high > rms_low * 2.5);
    }

    #[test]
    fn pomodoro_sync_and_quiet_mode_policy_guardrails() {
        assert_eq!(decide_pomodoro_ambient_action(false, false, true, false), None);
        assert_eq!(decide_pomodoro_ambient_action(true, false, true, false), Some(true));
        assert_eq!(decide_pomodoro_ambient_action(true, false, false, true), Some(false));
        assert_eq!(decide_pomodoro_ambient_action(true, true, true, true), Some(false));
        assert_eq!(decide_pomodoro_ambient_action(true, true, true, false), None);

        let st = start_ambient_sound(Some("fireplace"), Some(0.4), Some(true), true)
            .expect("dry_run start");
        assert!(st.playing);
        assert_eq!(st.preset, "fireplace");
        assert!(st.dry_run);
        let script = build_ambient_balloon_script(&st, UiLang::Ko);
        assert!(script.contains("__ambient_preset_rain__"));
        assert!(script.contains("__ambient_stop__"));
        let stopped = stop_ambient_sound();
        assert!(!stopped.playing);
    }
}
