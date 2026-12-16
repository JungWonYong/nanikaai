use crate::i18n::UiLang;
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub const MAX_BOND_SHELLS: usize = 32;
pub const MAX_BOND_LEVEL: u32 = 10;

/// Cumulative XP thresholds for Lv.1..=Lv.10.
pub const LEVEL_THRESHOLDS: [u32; 10] = [0, 30, 80, 150, 250, 380, 550, 760, 1020, 1350];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ShellBondRecord {
    pub xp: u32,
    pub pets_count: u32,
    pub chats_count: u32,
    pub pomodoros_count: u32,
    pub treats_given: u32,
    pub games_played: u32,
    pub games_won: u32,
    #[serde(default)]
    pub last_daily_bonus_date: String,
    #[serde(default)]
    pub last_interaction_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct BondStoreData {
    #[serde(default)]
    pub shells: BTreeMap<String, ShellBondRecord>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct BondSummary {
    pub shell_id: String,
    pub level: u32,
    pub xp: u32,
    pub level_xp: u32,
    pub next_level_span: u32,
    pub progress_pct: u32,
    pub title: String,
    pub pets_count: u32,
    pub chats_count: u32,
    pub pomodoros_count: u32,
    pub treats_given: u32,
    pub games_played: u32,
    pub games_won: u32,
    pub badges: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BondEventKind {
    Pet,
    Chat,
    PomodoroComplete,
    Treat,
    GamePlay,
    GameWin,
}

impl BondEventKind {
    pub fn xp_reward(self) -> u32 {
        match self {
            BondEventKind::Pet => 5,
            BondEventKind::Chat => 4,
            BondEventKind::PomodoroComplete => 15,
            BondEventKind::Treat => 8,
            BondEventKind::GamePlay => 4,
            BondEventKind::GameWin => 10,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RpsMove {
    Rock,
    Paper,
    Scissors,
}

impl RpsMove {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "rock" | "r" | "gu" | "グー" | "바위" | "묵" => Some(RpsMove::Rock),
            "paper" | "p" | "pa" | "パー" | "보" | "빠" => Some(RpsMove::Paper),
            "scissors" | "s" | "choki" | "チョキ" | "가위" | "찌" => Some(RpsMove::Scissors),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            RpsMove::Rock => "rock",
            RpsMove::Paper => "paper",
            RpsMove::Scissors => "scissors",
        }
    }

    pub fn label(self, lang: UiLang) -> &'static str {
        match (self, lang) {
            (RpsMove::Rock, UiLang::Ja) => "✊ グー",
            (RpsMove::Rock, UiLang::Ko) => "✊ 바위",
            (RpsMove::Rock, UiLang::En) => "✊ Rock",
            (RpsMove::Paper, UiLang::Ja) => "🖐 パー",
            (RpsMove::Paper, UiLang::Ko) => "🖐 보",
            (RpsMove::Paper, UiLang::En) => "🖐 Paper",
            (RpsMove::Scissors, UiLang::Ja) => "✌ チョキ",
            (RpsMove::Scissors, UiLang::Ko) => "✌ 가위",
            (RpsMove::Scissors, UiLang::En) => "✌ Scissors",
        }
    }

    pub fn from_index(idx: usize) -> Self {
        match idx % 3 {
            0 => RpsMove::Rock,
            1 => RpsMove::Paper,
            _ => RpsMove::Scissors,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RpsOutcome {
    Win,
    Lose,
    Draw,
}

pub struct QuizQuestion {
    pub id: usize,
    pub prompt_ja: &'static str,
    pub prompt_ko: &'static str,
    pub prompt_en: &'static str,
    pub choices_ja: [&'static str; 3],
    pub choices_ko: [&'static str; 3],
    pub choices_en: [&'static str; 3],
    pub correct_idx: usize,
    pub note_ja: &'static str,
    pub note_ko: &'static str,
    pub note_en: &'static str,
}

pub const QUIZ_BANK: &[QuizQuestion] = &[
    QuizQuestion {
        id: 0,
        prompt_ja: "Rust でメモリ安全性をコンパイル時に保証する中核の仕組みはどれ？",
        prompt_ko: "Rust에서 컴파일 타임에 메모리 안전성을 보장하는 핵심 메커니즘은?",
        prompt_en: "Which core Rust feature guarantees memory safety at compile time?",
        choices_ja: ["所有権と借用", "ガベージコレクタ", "動的型推論"],
        choices_ko: ["소유권과 빌림", "가비지 컬렉터", "동적 타이핑"],
        choices_en: ["Ownership & Borrowing", "Garbage Collector", "Dynamic Typing"],
        correct_idx: 0,
        note_ja: "所有権・借用チェッカーにより GC なしでデータ競合を防げるよ！",
        note_ko: "소유권과 빌림 검사기 덕분에 GC 없이도 데이터 경합을 막아줘요!",
        note_en: "Ownership and the borrow checker prevent data races without a GC!",
    },
    QuizQuestion {
        id: 1,
        prompt_ja: "ポモドーロ・テクニックの標準的な1セット（集中/休憩）は？",
        prompt_ko: "포모도로 기법의 가장 표준적인 1세트(집중/휴식) 시간은?",
        prompt_en: "What is the classic Pomodoro focus/break cycle duration?",
        choices_ja: ["15分 / 15分", "25分 / 5分", "60分 / 2分"],
        choices_ko: ["15분 / 15분", "25분 / 5분", "60분 / 2분"],
        choices_en: ["15m / 15m", "25m / 5m", "60m / 2m"],
        correct_idx: 1,
        note_ja: "25分集中＋5分休憩を4セットごとに長めの休憩をとるのが王道だよ！",
        note_ko: "25분 집중 + 5분 휴식을 4회 반복한 뒤 긴 휴식을 갖는 게 정석이에요!",
        note_en: "25 minutes focused work + 5 minutes break, with a longer break every 4 cycles!",
    },
    QuizQuestion {
        id: 2,
        prompt_ja: "HTTP ステータスコード 418 のユーモラスな意味は？",
        prompt_ko: "HTTP 상태 코드 418의 유머러스한 공식 의미는?",
        prompt_en: "What is the famous playful meaning of HTTP status code 418?",
        choices_ja: ["I'm a teapot", "Too Many Cats", "Coffee Required"],
        choices_ko: ["나는 찻주전자입니다", "고양이가 너무 많음", "커피가 필요함"],
        choices_en: ["I'm a teapot", "Too Many Cats", "Coffee Required"],
        correct_idx: 0,
        note_ja: "1998年のエイプリルフール RFC 2324 (HTCPCP) で定義された名物コードだよ！",
        note_ko: "1998년 만우절 RFC 2324(HTCPCP)에서 정의된 유명한 상태 코드예요!",
        note_en: "Defined in April Fools' RFC 2324 (Hyper Text Coffee Pot Control Protocol)!",
    },
    QuizQuestion {
        id: 3,
        prompt_ja: "集中用ブラウンノイズ（Brownian Noise）の名前の由来は？",
        prompt_ko: "집중용 브라운 노이즈(Brownian Noise) 이름의 유래는?",
        prompt_en: "Where does the name 'Brown noise' come from?",
        choices_ja: ["茶色のスピーカー", "植物学者ロバート・ブラウン", "コーヒー豆の焙煎色"],
        choices_ko: ["갈색 스피커", "식물학자 로버트 브라운", "커피 원두 로스팅 색"],
        choices_en: ["Brown speakers", "Botanist Robert Brown", "Roasted coffee beans"],
        correct_idx: 1,
        note_ja: "ブラウン運動を発見したロバート・ブラウンにちなみ、低音が心地よい音になるよ！",
        note_ko: "브라운 운동을 발견한 로버트 브라운에서 유래했어요. 깊은 저음이 집중에 좋아요!",
        note_en: "Named after Robert Brown (Brownian motion), giving it a warm deep spectrum!",
    },
    QuizQuestion {
        id: 4,
        prompt_ja: "「伺か」系ベースウェアで外部アプリからマスコットへ発話を送る定番プロトコルは？",
        prompt_ko: "'우카가카(伺か)' 계열 베이스웨어에서 외부 앱이 마스코트에게 대사를 보내는 전통 프로토콜은?",
        prompt_en: "Which classic protocol lets external apps send speech to Ukagaka mascots?",
        choices_ja: ["SSTP", "SMTP", "FTP"],
        choices_ko: ["SSTP", "SMTP", "FTP"],
        choices_en: ["SSTP", "SMTP", "FTP"],
        correct_idx: 0,
        note_ja: "Sakura Script Transfer Protocol (SSTP)！NanikaAi は SSTP/1.4 と MCP 両対応だよ！",
        note_ko: "Sakura Script Transfer Protocol(SSTP)! NanikaAi는 SSTP/1.4와 MCP를 모두 지원해요!",
        note_en: "Sakura Script Transfer Protocol (SSTP)! NanikaAi supports both SSTP/1.4 and MCP!",
    },
    QuizQuestion {
        id: 5,
        prompt_ja: "目の疲れを和らげる「20-20-20 ルール」で、20分ごとに何秒遠くを見るのが推奨？",
        prompt_ko: "눈의 피로를 줄이는 '20-20-20 규칙'에서 20분마다 몇 초간 멀리 보는 것이 좋을까요?",
        prompt_en: "In the '20-20-20 rule' for eye health, how many seconds should you look away?",
        choices_ja: ["5秒", "20秒", "120秒"],
        choices_ko: ["5초", "20초", "120초"],
        choices_en: ["5 seconds", "20 seconds", "120 seconds"],
        correct_idx: 1,
        note_ja: "20分ごとに20フィート（約6m）先を20秒間眺めると目がすっきりするよ！",
        note_ko: "20분마다 약 6m(20피트) 먼 곳을 20초간 바라보면 눈 피로가 크게 줄어요!",
        note_en: "Every 20 minutes, look 20 feet (~6m) away for 20 seconds to relax eye muscles!",
    },
];

static GAME_RNG_COUNTER: AtomicU64 = AtomicU64::new(1);

fn next_pseudo_rand(seed_mix: u64) -> u64 {
    let n = GAME_RNG_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut x = n
        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
        .wrapping_add(seed_mix ^ 0xbf58_476d_1ce4_e5b9);
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

pub fn bond_store_path(config_dir: &Path) -> PathBuf {
    config_dir.join("bond_stats.json")
}

pub fn level_for_xp(xp: u32) -> (u32, u32, u32, u32) {
    let mut lvl = 1u32;
    for (idx, &thresh) in LEVEL_THRESHOLDS.iter().enumerate() {
        if xp >= thresh {
            lvl = (idx as u32) + 1;
        }
    }
    let cur_base = LEVEL_THRESHOLDS[(lvl - 1) as usize];
    if lvl >= MAX_BOND_LEVEL {
        return (MAX_BOND_LEVEL, xp.saturating_sub(cur_base), 0, 100);
    }
    let next_base = LEVEL_THRESHOLDS[lvl as usize];
    let span = next_base.saturating_sub(cur_base).max(1);
    let in_level = xp.saturating_sub(cur_base).min(span);
    let pct = ((in_level as f64 / span as f64) * 100.0).round() as u32;
    (lvl, in_level, span, pct.min(100))
}

pub fn bond_title_for_level(level: u32, lang: UiLang) -> &'static str {
    match (level.clamp(1, MAX_BOND_LEVEL), lang) {
        (1, UiLang::Ja) => "はじめまして",
        (1, UiLang::Ko) => "설레는 첫인사",
        (1, UiLang::En) => "New Acquaintance",
        (2, UiLang::Ja) => "顔なじみ",
        (2, UiLang::Ko) => "반가운 이웃",
        (2, UiLang::En) => "Friendly Face",
        (3, UiLang::Ja) => "仲良し相棒",
        (3, UiLang::Ko) => "단짝 콤비",
        (3, UiLang::En) => "Trusted Buddy",
        (4, UiLang::Ja) => "頼れるデスク仲間",
        (4, UiLang::Ko) => "든든한 작업 메이트",
        (4, UiLang::En) => "Desk Sidekick",
        (5, UiLang::Ja) => "心強いパートナー",
        (5, UiLang::Ko) => "믿음직한 파트너",
        (5, UiLang::En) => "Reliable Partner",
        (6, UiLang::Ja) => "以心伝心",
        (6, UiLang::Ko) => "이심전심",
        (6, UiLang::En) => "In Sync",
        (7, UiLang::Ja) => "かけがえのない相棒",
        (7, UiLang::Ko) => "소중한 소울메이트",
        (7, UiLang::En) => "Kindred Spirit",
        (8, UiLang::Ja) => "最強の作業バディ",
        (8, UiLang::Ko) => "최강의 집중 버디",
        (8, UiLang::En) => "Flow-State Ally",
        (9, UiLang::Ja) => "絆マスター",
        (9, UiLang::Ko) => "유대 마스터",
        (9, UiLang::En) => "Bond Master",
        (_, UiLang::Ja) => "伝説のデュオ",
        (_, UiLang::Ko) => "전설의 듀오",
        (_, UiLang::En) => "Legendary Duo",
    }
}

pub fn compute_badges(rec: &ShellBondRecord, lang: UiLang) -> Vec<String> {
    let mut out = Vec::new();
    if rec.pets_count >= 5 {
        out.push(match lang {
            UiLang::Ja => "🫶 なでなで名人".to_string(),
            UiLang::Ko => "🫶 쓰다듬기 장인".to_string(),
            UiLang::En => "🫶 Head-Pat Pro".to_string(),
        });
    }
    if rec.pomodoros_count >= 3 {
        out.push(match lang {
            UiLang::Ja => "🍅 集中バディ".to_string(),
            UiLang::Ko => "🍅 집중 버디".to_string(),
            UiLang::En => "🍅 Focus Buddy".to_string(),
        });
    }
    if rec.games_won >= 3 {
        out.push(match lang {
            UiLang::Ja => "🏆 勝負師".to_string(),
            UiLang::Ko => "🏆 미니게임 고수".to_string(),
            UiLang::En => "🏆 Game Champ".to_string(),
        });
    }
    if rec.treats_given >= 3 {
        out.push(match lang {
            UiLang::Ja => "🍰 スイーツ常連".to_string(),
            UiLang::Ko => "🍰 간식 단골".to_string(),
            UiLang::En => "🍰 Treat Patron".to_string(),
        });
    }
    out
}

pub fn load_bond_store(config_dir: &Path) -> BondStoreData {
    let path = bond_store_path(config_dir);
    let Ok(raw) = fs::read_to_string(&path) else {
        return BondStoreData::default();
    };
    let mut data: BondStoreData = serde_json::from_str(&raw).unwrap_or_default();
    while data.shells.len() > MAX_BOND_SHELLS {
        if let Some(first_key) = data.shells.keys().next().cloned() {
            data.shells.remove(&first_key);
        } else {
            break;
        }
    }
    data
}

pub fn save_bond_store(config_dir: &Path, data: &BondStoreData) -> Result<(), String> {
    fs::create_dir_all(config_dir).map_err(|e| format!("create bond dir: {e}"))?;
    let path = bond_store_path(config_dir);
    let payload =
        serde_json::to_string_pretty(data).map_err(|e| format!("serialize bond store: {e}"))?;
    if fs::read(&path).ok().as_deref() == Some(payload.as_bytes()) {
        return Ok(());
    }
    let tmp = config_dir.join("bond_stats.json.tmp");
    fs::write(&tmp, payload.as_bytes()).map_err(|e| format!("write bond tmp: {e}"))?;
    if fs::rename(&tmp, &path).is_err() {
        let _ = fs::remove_file(&path);
        fs::rename(&tmp, &path).map_err(|e| format!("rename bond file: {e}"))?;
    }
    Ok(())
}

fn clean_shell_key(shell_id: &str) -> String {
    let s = shell_id.trim();
    if s.is_empty() {
        "neo_default".to_string()
    } else {
        s.chars().take(64).collect()
    }
}

pub fn summarize_bond(shell_id: &str, rec: &ShellBondRecord, lang: UiLang) -> BondSummary {
    let key = clean_shell_key(shell_id);
    let (level, level_xp, next_level_span, progress_pct) = level_for_xp(rec.xp);
    BondSummary {
        shell_id: key,
        level,
        xp: rec.xp,
        level_xp,
        next_level_span,
        progress_pct,
        title: bond_title_for_level(level, lang).to_string(),
        pets_count: rec.pets_count,
        chats_count: rec.chats_count,
        pomodoros_count: rec.pomodoros_count,
        treats_given: rec.treats_given,
        games_played: rec.games_played,
        games_won: rec.games_won,
        badges: compute_badges(rec, lang),
    }
}

pub fn get_shell_bond_summary(config_dir: &Path, shell_id: &str, lang: UiLang) -> BondSummary {
    let store = load_bond_store(config_dir);
    let key = clean_shell_key(shell_id);
    let rec = store.shells.get(&key).cloned().unwrap_or_default();
    summarize_bond(&key, &rec, lang)
}

/// Record an interaction event, apply daily first-interaction bonus (+10 XP once/day), persist atomically.
/// Returns `(updated_summary, gained_xp, leveled_up)`.
pub fn record_bond_event(
    config_dir: &Path,
    shell_id: &str,
    kind: BondEventKind,
    lang: UiLang,
    persist: bool,
) -> (BondSummary, u32, bool) {
    let mut store = if persist {
        load_bond_store(config_dir)
    } else {
        BondStoreData::default()
    };
    let key = clean_shell_key(shell_id);
    if !store.shells.contains_key(&key) && store.shells.len() >= MAX_BOND_SHELLS {
        if let Some(first_key) = store.shells.keys().next().cloned() {
            store.shells.remove(&first_key);
        }
    }
    let rec = store.shells.entry(key.clone()).or_default();
    let prev_lvl = level_for_xp(rec.xp).0;
    let mut gain = kind.xp_reward();
    let today = Local::now().format("%Y-%m-%d").to_string();
    if rec.last_daily_bonus_date != today {
        rec.last_daily_bonus_date = today;
        gain = gain.saturating_add(10);
    }
    rec.xp = rec.xp.saturating_add(gain).min(99_999);
    rec.last_interaction_at = Local::now().to_rfc3339();
    match kind {
        BondEventKind::Pet => rec.pets_count = rec.pets_count.saturating_add(1),
        BondEventKind::Chat => rec.chats_count = rec.chats_count.saturating_add(1),
        BondEventKind::PomodoroComplete => {
            rec.pomodoros_count = rec.pomodoros_count.saturating_add(1)
        }
        BondEventKind::Treat => rec.treats_given = rec.treats_given.saturating_add(1),
        BondEventKind::GamePlay => rec.games_played = rec.games_played.saturating_add(1),
        BondEventKind::GameWin => {
            rec.games_played = rec.games_played.saturating_add(1);
            rec.games_won = rec.games_won.saturating_add(1);
        }
    }
    let summary = summarize_bond(&key, rec, lang);
    let leveled_up = summary.level > prev_lvl;
    if persist {
        let _ = save_bond_store(config_dir, &store);
    }
    (summary, gain, leveled_up)
}

pub fn reset_shell_bond(config_dir: &Path, shell_id: &str, lang: UiLang) -> BondSummary {
    let mut store = load_bond_store(config_dir);
    let key = clean_shell_key(shell_id);
    store.shells.remove(&key);
    let _ = save_bond_store(config_dir, &store);
    summarize_bond(&key, &ShellBondRecord::default(), lang)
}

pub fn evaluate_rps(user: RpsMove, bot: RpsMove) -> RpsOutcome {
    match (user, bot) {
        (a, b) if a == b => RpsOutcome::Draw,
        (RpsMove::Rock, RpsMove::Scissors)
        | (RpsMove::Paper, RpsMove::Rock)
        | (RpsMove::Scissors, RpsMove::Paper) => RpsOutcome::Win,
        _ => RpsOutcome::Lose,
    }
}

pub fn play_rps_round(
    config_dir: &Path,
    shell_id: &str,
    user_move: RpsMove,
    bot_override: Option<RpsMove>,
    lang: UiLang,
    persist: bool,
) -> (RpsMove, RpsOutcome, BondSummary, u32, String) {
    let bot_move = bot_override.unwrap_or_else(|| {
        let idx = (next_pseudo_rand(user_move as u64 + 7) % 3) as usize;
        RpsMove::from_index(idx)
    });
    let outcome = evaluate_rps(user_move, bot_move);
    let kind = if outcome == RpsOutcome::Win {
        BondEventKind::GameWin
    } else {
        BondEventKind::GamePlay
    };
    let (summary, gain, leveled_up) = record_bond_event(config_dir, shell_id, kind, lang, persist);
    let script = build_rps_result_script(user_move, bot_move, outcome, &summary, gain, leveled_up, lang);
    (bot_move, outcome, summary, gain, script)
}

pub fn pick_quiz_question(preferred_id: Option<usize>) -> &'static QuizQuestion {
    if let Some(id) = preferred_id {
        if let Some(q) = QUIZ_BANK.get(id) {
            return q;
        }
    }
    let idx = (next_pseudo_rand(0x5155_495a) as usize) % QUIZ_BANK.len();
    &QUIZ_BANK[idx]
}

pub fn format_heart_bar(pct: u32) -> String {
    let filled = ((pct.min(100) as f32) / 10.0).round() as usize;
    let empty = 10usize.saturating_sub(filled);
    format!("{}{}", "♥".repeat(filled), "♡".repeat(empty))
}

pub fn build_bond_hub_script(summary: &BondSummary, lang: UiLang) -> String {
    let bar = format_heart_bar(summary.progress_pct);
    let badges_line = if summary.badges.is_empty() {
        match lang {
            UiLang::Ja => "バッジ: まだなし（なでなで・集中・ミニゲームで解放！）".to_string(),
            UiLang::Ko => "배지: 아직 없음 (쓰다듬기·집중·미니게임으로 해금!)".to_string(),
            UiLang::En => "Badges: None yet (unlock via pats, focus, & mini-games!)".to_string(),
        }
    } else {
        summary.badges.join(" · ")
    };
    let xp_line = if summary.next_level_span == 0 {
        format!("XP {} (MAX)", summary.xp)
    } else {
        format!(
            "XP {} ({}/{})",
            summary.xp, summary.level_xp, summary.next_level_span
        )
    };

    match lang {
        UiLang::Ja => format!(
            "\\_q\\0\\s[5]💖 絆レベル Lv.{lvl}「{title}」\\n\
             {bar} {pct}% · {xp_line}\\n\
             なでなで {pets} · 会話 {chats} · 集中 {pomo} · 勝利 {wins}/{games}\\n\
             {badges_line}\\n\
             \\q[✊ じゃんけん勝負,__bond_rps_menu__] \\q[🧠 30秒クイズ,__bond_quiz_next__]\\n\
             \\q[🍰 おやつを贈る (+8 XP),__bond_give_treat__]\\_q\\e",
            lvl = summary.level,
            title = summary.title,
            pct = summary.progress_pct,
            pets = summary.pets_count,
            chats = summary.chats_count,
            pomo = summary.pomodoros_count,
            wins = summary.games_won,
            games = summary.games_played,
        ),
        UiLang::Ko => format!(
            "\\_q\\0\\s[5]💖 유대 레벨 Lv.{lvl}「{title}」\\n\
             {bar} {pct}% · {xp_line}\\n\
             쓰다듬기 {pets} · 대화 {chats} · 집중 {pomo} · 승리 {wins}/{games}\\n\
             {badges_line}\\n\
             \\q[✊ 가위바위보 한 판,__bond_rps_menu__] \\q[🧠 30초 브레인 퀴즈,__bond_quiz_next__]\\n\
             \\q[🍰 간식 주기 (+8 XP),__bond_give_treat__]\\_q\\e",
            lvl = summary.level,
            title = summary.title,
            pct = summary.progress_pct,
            pets = summary.pets_count,
            chats = summary.chats_count,
            pomo = summary.pomodoros_count,
            wins = summary.games_won,
            games = summary.games_played,
        ),
        UiLang::En => format!(
            "\\_q\\0\\s[5]💖 Bond Level Lv.{lvl} \"{title}\"\\n\
             {bar} {pct}% · {xp_line}\\n\
             Pats {pets} · Chats {chats} · Focus {pomo} · Wins {wins}/{games}\\n\
             {badges_line}\\n\
             \\q[✊ Rock-Paper-Scissors,__bond_rps_menu__] \\q[🧠 30s Trivia Quiz,__bond_quiz_next__]\\n\
             \\q[🍰 Give Treat (+8 XP),__bond_give_treat__]\\_q\\e",
            lvl = summary.level,
            title = summary.title,
            pct = summary.progress_pct,
            pets = summary.pets_count,
            chats = summary.chats_count,
            pomo = summary.pomodoros_count,
            wins = summary.games_won,
            games = summary.games_played,
        ),
    }
}

pub fn build_rps_menu_script(lang: UiLang) -> String {
    match lang {
        UiLang::Ja => format!(
            "\\_q\\0\\s[0]✊ じゃんけん勝負！どれを出す？\\n\
             \\q[{r},__bond_rps_rock__] \\q[{s},__bond_rps_scissors__] \\q[{p},__bond_rps_paper__]\\n\
             \\q[💖 絆ハブへ戻る,__bond_hub__]\\_q\\e",
            r = RpsMove::Rock.label(lang),
            s = RpsMove::Scissors.label(lang),
            p = RpsMove::Paper.label(lang),
        ),
        UiLang::Ko => format!(
            "\\_q\\0\\s[0]✊ 가위바위보 승부! 무엇을 낼까요?\\n\
             \\q[{r},__bond_rps_rock__] \\q[{s},__bond_rps_scissors__] \\q[{p},__bond_rps_paper__]\\n\
             \\q[💖 유대 허브로 돌아가기,__bond_hub__]\\_q\\e",
            r = RpsMove::Rock.label(lang),
            s = RpsMove::Scissors.label(lang),
            p = RpsMove::Paper.label(lang),
        ),
        UiLang::En => format!(
            "\\_q\\0\\s[0]✊ Rock-Paper-Scissors! Pick your move:\\n\
             \\q[{r},__bond_rps_rock__] \\q[{s},__bond_rps_scissors__] \\q[{p},__bond_rps_paper__]\\n\
             \\q[💖 Back to Bond Hub,__bond_hub__]\\_q\\e",
            r = RpsMove::Rock.label(lang),
            s = RpsMove::Scissors.label(lang),
            p = RpsMove::Paper.label(lang),
        ),
    }
}

fn build_rps_result_script(
    user: RpsMove,
    bot: RpsMove,
    outcome: RpsOutcome,
    summary: &BondSummary,
    gain: u32,
    leveled_up: bool,
    lang: UiLang,
) -> String {
    let surf = match outcome {
        RpsOutcome::Win => 1,
        RpsOutcome::Lose => 5,
        RpsOutcome::Draw => 0,
    };
    let lvl_note = if leveled_up {
        match lang {
            UiLang::Ja => format!("\\n🎉 レベルアップ！Lv.{}「{}」になったよ！", summary.level, summary.title),
            UiLang::Ko => format!("\\n🎉 레벨 업! Lv.{}「{}」 달성!", summary.level, summary.title),
            UiLang::En => format!("\\n🎉 Level Up! Reached Lv.{} \"{}\"!", summary.level, summary.title),
        }
    } else {
        String::new()
    };
    let verdict = match (outcome, lang) {
        (RpsOutcome::Win, UiLang::Ja) => "くっ…あなたの勝ち！お見事だよ！",
        (RpsOutcome::Lose, UiLang::Ja) => "やったー！私の勝ちだよ！",
        (RpsOutcome::Draw, UiLang::Ja) => "あいこだね！息ぴったり！",
        (RpsOutcome::Win, UiLang::Ko) => "앗… 당신의 승리! 정말 잘하시네요!",
        (RpsOutcome::Lose, UiLang::Ko) => "야호! 이번 판은 제가 이겼어요!",
        (RpsOutcome::Draw, UiLang::Ko) => "비겼네요! 호흡이 척척 맞아요!",
        (RpsOutcome::Win, UiLang::En) => "Whoa, you win! Nice read!",
        (RpsOutcome::Lose, UiLang::En) => "Yay! I won this round!",
        (RpsOutcome::Draw, UiLang::En) => "It's a draw! Great minds think alike!",
    };
    let (again_lbl, hub_lbl) = match lang {
        UiLang::Ja => ("🔄 もう一回", "💖 絆ハブ"),
        UiLang::Ko => ("🔄 한 판 더", "💖 유대 허브"),
        UiLang::En => ("🔄 Play Again", "💖 Bond Hub"),
    };
    format!(
        "\\_q\\0\\s[{surf}]{u} vs {b}\\n{verdict} (+{gain} XP · Lv.{lvl}){lvl_note}\\n\
         \\q[{again_lbl},__bond_rps_menu__] \\q[{hub_lbl},__bond_hub__]\\_q\\e",
        u = user.label(lang),
        b = bot.label(lang),
        lvl = summary.level,
    )
}

pub fn build_quiz_question_script(q: &QuizQuestion, lang: UiLang) -> String {
    let (prompt, choices, back) = match lang {
        UiLang::Ja => (q.prompt_ja, q.choices_ja, "💖 絆ハブへ戻る"),
        UiLang::Ko => (q.prompt_ko, q.choices_ko, "💖 유대 허브로 돌아가기"),
        UiLang::En => (q.prompt_en, q.choices_en, "💖 Back to Bond Hub"),
    };
    let mut out = format!("\\_q\\0\\s[0]🧠 Q{}: {prompt}\\n", q.id + 1);
    for (idx, c) in choices.iter().enumerate() {
        out.push_str(&format!(
            "\\n\\q[{}. {c},__bond_quiz_ans_{}_{}__]",
            idx + 1,
            q.id,
            idx
        ));
    }
    out.push_str(&format!("\\n\\q[{back},__bond_hub__]\\_q\\e"));
    out
}

pub fn answer_quiz_question(
    config_dir: &Path,
    shell_id: &str,
    quiz_id: usize,
    choice_idx: usize,
    lang: UiLang,
    persist: bool,
) -> Result<(bool, BondSummary, u32, String), String> {
    let q = QUIZ_BANK
        .get(quiz_id)
        .ok_or_else(|| format!("Invalid quiz_id '{quiz_id}'"))?;
    if choice_idx >= 3 {
        return Err(format!("Invalid choice_idx '{choice_idx}' (expected 0..=2)"));
    }
    let correct = choice_idx == q.correct_idx;
    let kind = if correct {
        BondEventKind::GameWin
    } else {
        BondEventKind::GamePlay
    };
    let (summary, gain, leveled_up) = record_bond_event(config_dir, shell_id, kind, lang, persist);
    let note = match lang {
        UiLang::Ja => q.note_ja,
        UiLang::Ko => q.note_ko,
        UiLang::En => q.note_en,
    };
    let header = match (correct, lang) {
        (true, UiLang::Ja) => "✅ 大正解！すごい！",
        (false, UiLang::Ja) => "💡 惜しい！もう一歩だよ！",
        (true, UiLang::Ko) => "✅ 정답이에요! 대단해요!",
        (false, UiLang::Ko) => "💡 아쉽네요! 다음엔 맞힐 수 있어요!",
        (true, UiLang::En) => "✅ Spot on! Great job!",
        (false, UiLang::En) => "💡 Close one! Nice try!",
    };
    let lvl_note = if leveled_up {
        match lang {
            UiLang::Ja => format!("\\n🎉 レベルアップ！Lv.{}「{}」！", summary.level, summary.title),
            UiLang::Ko => format!("\\n🎉 레벨 업! Lv.{}「{}」!", summary.level, summary.title),
            UiLang::En => format!("\\n🎉 Level Up! Lv.{} \"{}\"!", summary.level, summary.title),
        }
    } else {
        String::new()
    };
    let (next_lbl, hub_lbl) = match lang {
        UiLang::Ja => ("➡ 次のクイズ", "💖 絆ハブ"),
        UiLang::Ko => ("➡ 다음 퀴즈", "💖 유대 허브"),
        UiLang::En => ("➡ Next Quiz", "💖 Bond Hub"),
    };
    let surf = if correct { 5 } else { 0 };
    let script = format!(
        "\\_q\\0\\s[{surf}]{header} (+{gain} XP · Lv.{lvl})\\n{note}{lvl_note}\\n\
         \\q[{next_lbl},__bond_quiz_next__] \\q[{hub_lbl},__bond_hub__]\\_q\\e",
        lvl = summary.level,
    );
    Ok((correct, summary, gain, script))
}

pub fn build_treat_reaction_script(
    summary: &BondSummary,
    gain: u32,
    leveled_up: bool,
    lang: UiLang,
) -> String {
    let lvl_note = if leveled_up {
        match lang {
            UiLang::Ja => format!("\\n🎉 レベルアップ！Lv.{}「{}」になったよ！", summary.level, summary.title),
            UiLang::Ko => format!("\\n🎉 레벨 업! Lv.{}「{}」 달성!", summary.level, summary.title),
            UiLang::En => format!("\\n🎉 Level Up! Reached Lv.{} \"{}\"!", summary.level, summary.title),
        }
    } else {
        String::new()
    };
    match lang {
        UiLang::Ja => format!(
            "\\_q\\0\\s[5]🍰 わぁ、おやつありがとう！元気いっぱいだよ！(＋{gain} XP · Lv.{lvl}){lvl_note}\\1\\s[12]おっ、俺の分もあるか？\\n\\0\\q[💖 絆ハブへ戻る,__bond_hub__]\\_q\\e",
            lvl = summary.level
        ),
        UiLang::Ko => format!(
            "\\_q\\0\\s[5]🍰 와, 맛있는 간식 고마워요! 힘이 펄펄 나요! (+{gain} XP · Lv.{lvl}){lvl_note}\\1\\s[12]오, 내 몫도 남겨뒀지?\\n\\0\\q[💖 유대 허브로 돌아가기,__bond_hub__]\\_q\\e",
            lvl = summary.level
        ),
        UiLang::En => format!(
            "\\_q\\0\\s[5]🍰 Yay, thank you for the treat! Feeling energized! (+{gain} XP · Lv.{lvl}){lvl_note}\\1\\s[12]Hey, save a bite for me too!\\n\\0\\q[💖 Back to Bond Hub,__bond_hub__]\\_q\\e",
            lvl = summary.level
        ),
    }
}

pub fn bond_summary_json(summary: &BondSummary) -> Value {
    json!({
        "shell_id": summary.shell_id,
        "level": summary.level,
        "max_level": MAX_BOND_LEVEL,
        "xp": summary.xp,
        "level_xp": summary.level_xp,
        "next_level_span": summary.next_level_span,
        "progress_pct": summary.progress_pct,
        "title": summary.title,
        "pets_count": summary.pets_count,
        "chats_count": summary.chats_count,
        "pomodoros_count": summary.pomodoros_count,
        "treats_given": summary.treats_given,
        "games_played": summary.games_played,
        "games_won": summary.games_won,
        "badges": summary.badges,
        "quiz_count": QUIZ_BANK.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bond_xp_leveling_badges_and_atomic_persistence() {
        let tmp = std::env::temp_dir().join(format!(
            "nanikaai_bond_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);

        let (s1, g1, up1) = record_bond_event(&tmp, "neo_default", BondEventKind::Pet, UiLang::Ko, true);
        assert_eq!(g1, 15); // 5 pet + 10 daily first-interaction bonus
        assert_eq!(s1.level, 1);
        assert!(!up1);

        // Second event same day -> no duplicate daily bonus, PomodoroComplete = +15 -> XP 30 -> Level 2!
        let (s2, g2, up2) = record_bond_event(
            &tmp,
            "neo_default",
            BondEventKind::PomodoroComplete,
            UiLang::Ko,
            true,
        );
        assert_eq!(g2, 15);
        assert_eq!(s2.xp, 30);
        assert_eq!(s2.level, 2);
        assert!(up2);

        // Reload from disk & verify shell isolation
        let reloaded = get_shell_bond_summary(&tmp, "neo_default", UiLang::Ko);
        assert_eq!(reloaded.xp, 30);
        assert_eq!(reloaded.level, 2);
        let other = get_shell_bond_summary(&tmp, "mayura", UiLang::Ko);
        assert_eq!(other.xp, 0);
        assert_eq!(other.level, 1);

        let hub = build_bond_hub_script(&reloaded, UiLang::Ko);
        assert!(hub.contains("Lv.2"));
        assert!(hub.contains("__bond_rps_menu__"));
        assert!(hub.contains("__bond_quiz_next__"));
        assert!(hub.contains("__bond_give_treat__"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn rps_and_quiz_mechanics_award_xp_and_reject_invalid_inputs() {
        assert_eq!(evaluate_rps(RpsMove::Rock, RpsMove::Scissors), RpsOutcome::Win);
        assert_eq!(evaluate_rps(RpsMove::Rock, RpsMove::Paper), RpsOutcome::Lose);
        assert_eq!(evaluate_rps(RpsMove::Paper, RpsMove::Paper), RpsOutcome::Draw);

        let tmp = std::env::temp_dir().join(format!(
            "nanikaai_bond_game_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        let (bot, out, sum, gain, script) = play_rps_round(
            &tmp,
            "neo_default",
            RpsMove::Rock,
            Some(RpsMove::Scissors),
            UiLang::En,
            true,
        );
        assert_eq!(bot, RpsMove::Scissors);
        assert_eq!(out, RpsOutcome::Win);
        assert_eq!(sum.games_won, 1);
        assert!(gain >= 10);
        assert!(script.contains("__bond_rps_menu__"));

        let (ok, sum2, _, q_script) =
            answer_quiz_question(&tmp, "neo_default", 0, 0, UiLang::Ja, true).expect("quiz 0");
        assert!(ok);
        assert_eq!(sum2.games_won, 2);
        assert!(q_script.contains("__bond_quiz_next__"));
        assert!(answer_quiz_question(&tmp, "neo_default", 999, 0, UiLang::Ja, false).is_err());
        assert!(answer_quiz_question(&tmp, "neo_default", 0, 5, UiLang::Ja, false).is_err());

        let _ = fs::remove_dir_all(&tmp);
    }
}
