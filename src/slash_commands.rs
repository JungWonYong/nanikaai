use crate::i18n::UiLang;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const MAX_SLASH_INPUT_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlashCommandDef {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub takes_args: bool,
    pub usage_ja: &'static str,
    pub usage_ko: &'static str,
    pub usage_en: &'static str,
    pub desc_ja: &'static str,
    pub desc_ko: &'static str,
    pub desc_en: &'static str,
    pub icon: &'static str,
}

impl SlashCommandDef {
    pub fn desc(&self, lang: UiLang) -> &'static str {
        match lang {
            UiLang::Ja => self.desc_ja,
            UiLang::Ko => self.desc_ko,
            UiLang::En => self.desc_en,
        }
    }

    pub fn usage(&self, lang: UiLang) -> &'static str {
        match lang {
            UiLang::Ja => self.usage_ja,
            UiLang::Ko => self.usage_ko,
            UiLang::En => self.usage_en,
        }
    }
}

pub const SLASH_COMMANDS: &[SlashCommandDef] = &[
    SlashCommandDef {
        name: "help",
        aliases: &["?", "cmd", "commands", "palette", "도움", "명령", "ヘルプ"],
        takes_args: false,
        usage_ja: "/help",
        usage_ko: "/help",
        usage_en: "/help",
        desc_ja: "スラッシュコマンド一覧パレットを表示",
        desc_ko: "슬래시 명령 팔레트(26종) 표시",
        desc_en: "Show interactive Slash Command Palette",
        icon: "⚡",
    },
    SlashCommandDef {
        name: "pomo",
        aliases: &["pomodoro", "focus", "timer", "포모", "집중", "타이머", "ポモドーロ"],
        takes_args: true,
        usage_ja: "/pomo [start|pause|stop|skip|report]",
        usage_ko: "/pomo [start|pause|stop|skip|report]",
        usage_en: "/pomo [start|pause|stop|skip|report]",
        desc_ja: "ポモドーロ集中タイマー制御・集計表示",
        desc_ko: "포모도로 집중 타이머 제어·리포트",
        desc_en: "Control Pomodoro focus timer or report",
        icon: "🍅",
    },
    SlashCommandDef {
        name: "ambient",
        aliases: &["sound", "rain", "noise", "lofi", "환경음", "빗소리", "環境音"],
        takes_args: true,
        usage_ja: "/ambient [rain|fireplace|brown_noise|lofi_drone|stop]",
        usage_ko: "/ambient [rain|fireplace|brown_noise|lofi_drone|stop]",
        usage_en: "/ambient [rain|fireplace|brown_noise|lofi_drone|stop]",
        desc_ja: "集中環境音ミキサー切替・停止",
        desc_ko: "집중 환경음 사운드스케이프 믹서 제어",
        desc_en: "Control procedural ambient focus soundscape",
        icon: "🎧",
    },
    SlashCommandDef {
        name: "brief",
        aliases: &["briefing", "morning", "today", "브리핑", "아침", "ブリーフィング"],
        takes_args: false,
        usage_ja: "/brief",
        usage_ko: "/brief",
        usage_en: "/brief",
        desc_ja: "今日の予定・メモ・集中ストリーク朝ブリーフィング",
        desc_ko: "오늘 일정·메모·집중 스트릭 아침 브리핑",
        desc_en: "Speak Ambient Morning Briefing summary",
        icon: "🌅",
    },
    SlashCommandDef {
        name: "memo",
        aliases: &["note", "todo", "메모", "할일", "メモ"],
        takes_args: true,
        usage_ja: "/memo [追加する内容]",
        usage_ko: "/memo [추가할 메모 내용]",
        usage_en: "/memo [note text]",
        desc_ja: "付箋メモ一覧を表示または即座に追加",
        desc_ko: "퀵 메모 목록 표시 또는 즉시 추가",
        desc_en: "Show sticky memos or add a quick note",
        icon: "📝",
    },
    SlashCommandDef {
        name: "capture",
        aliases: &["dump", "brain", "정리", "캡처", "整理"],
        takes_args: true,
        usage_ja: "/capture [箇条書きテキスト]",
        usage_ko: "/capture [정리할 텍스트]",
        usage_en: "/capture [bullet text]",
        desc_ja: "ブレインダンプをダイアリー・メモへ自動整理",
        desc_ko: "브레인덤프를 다이어리·메모로 자동 분류",
        desc_en: "Auto-route brain dump to Diary & Memos",
        icon: "📥",
    },
    SlashCommandDef {
        name: "diary",
        aliases: &["book", "tasks", "다이어리", "일지", "ダイアリー"],
        takes_args: false,
        usage_ja: "/diary",
        usage_ko: "/diary",
        usage_en: "/diary",
        desc_ja: "見開きタスクダイアリーウィンドウを表示/切替",
        desc_ko: "펼친 태스크 다이어리 창 열기/전환",
        desc_en: "Open or toggle Open-Book Task Diary",
        icon: "📓",
    },
    SlashCommandDef {
        name: "bond",
        aliases: &["game", "play", "rps", "quiz", "treat", "유대", "놀이", "게임", "간식", "絆"],
        takes_args: true,
        usage_ja: "/bond [hub|treat|rps|quiz]",
        usage_ko: "/bond [hub|treat|rps|quiz]",
        usage_en: "/bond [hub|treat|rps|quiz]",
        desc_ja: "絆レベル確認・おやつ・30秒ミニ遊び",
        desc_ko: "유대 레벨 확인·간식·30초 미니 놀이",
        desc_en: "Open Bond Hub, give treat, or play mini-game",
        icon: "💖",
    },
    SlashCommandDef {
        name: "backlog",
        aliases: &["history", "search", "백로그", "기록", "검색", "ログ"],
        takes_args: true,
        usage_ja: "/backlog [検索キーワード]",
        usage_ko: "/backlog [검색 키워드]",
        usage_en: "/backlog [keyword]",
        desc_ja: "発話バックログ表示・キーワード検索",
        desc_ko: "발화 백로그 표시 또는 키워드 검색",
        desc_en: "Show or keyword-search dialogue backlog",
        icon: "🗂",
    },
    SlashCommandDef {
        name: "pins",
        aliases: &["pinned", "fav", "favorite", "핀", "즐겨찾기", "ピン"],
        takes_args: false,
        usage_ja: "/pins",
        usage_ko: "/pins",
        usage_en: "/pins",
        desc_ja: "お気に入りピン留め発話一覧を表示",
        desc_ko: "즐겨찾기 핀 고정 발화 목록 표시",
        desc_en: "Show pinned favorite replies",
        icon: "📌",
    },
    SlashCommandDef {
        name: "calendar",
        aliases: &["cal", "agenda", "schedule", "일정", "캘린더", "予定"],
        takes_args: false,
        usage_ja: "/calendar",
        usage_ko: "/calendar",
        usage_en: "/calendar",
        desc_ja: "直近のカレンダー予定・出発目安を表示",
        desc_ko: "다가오는 캘린더 일정·출발 안내 표시",
        desc_en: "Show upcoming calendar agenda",
        icon: "📅",
    },
    SlashCommandDef {
        name: "quiet",
        aliases: &["dnd", "mute", "조용", "방해금지", "おやすみ"],
        takes_args: true,
        usage_ja: "/quiet [on|off|toggle]",
        usage_ko: "/quiet [on|off|toggle]",
        usage_en: "/quiet [on|off|toggle]",
        desc_ja: "おやすみモード（音声・雑談ミュート）切替",
        desc_ko: "방해 금지(음성·잡담 음소거) 모드 전환",
        desc_en: "Toggle Quiet / Do-Not-Disturb mode",
        icon: "🌙",
    },
    SlashCommandDef {
        name: "settings",
        aliases: &["config", "pref", "prefs", "설정", "設定"],
        takes_args: true,
        usage_ja: "/settings [0|1|2|3]",
        usage_ko: "/settings [0|1|2|3]",
        usage_en: "/settings [0|1|2|3]",
        desc_ja: "ネイティブ設定パネルを開く（タブ指定可）",
        desc_ko: "네이티브 설정 패널 열기(탭 지정 가능)",
        desc_en: "Open native Settings Panel (optional tab 0-3)",
        icon: "⚙",
    },
    SlashCommandDef {
        name: "wellness",
        aliases: &["eye", "rest", "water", "stretch", "휴식", "눈", "웰니스", "休憩"],
        takes_args: true,
        usage_ja: "/wellness [on|off|now|done|snooze]",
        usage_ko: "/wellness [on|off|now|done|snooze]",
        usage_en: "/wellness [on|off|now|done|snooze]",
        desc_ja: "20-20-20 目の休憩・水分・ストレッチ通知制御",
        desc_ko: "20-20-20 눈 휴식·수분·스트레칭 리마인더",
        desc_en: "20-20-20 eye-rest, hydration & stretch care",
        icon: "🌿",
    },
    SlashCommandDef {
        name: "do",
        aliases: &[
            "mission",
            "secretary",
            "task",
            "board",
            "chalkboard",
            "비서",
            "작업",
            "칠판",
            "黒板",
            "秘書",
        ],
        takes_args: true,
        usage_ja: "/do [morning|clip|notes|wrapup|risk|history|approve|reject|board|作業名]",
        usage_ko: "/do [morning|clip|notes|wrapup|risk|history|approve|reject|board|작업명]",
        usage_en: "/do [morning|clip|notes|wrapup|risk|history|approve|reject|board|mission]",
        desc_ja: "AI秘書ミッション実行・作業黒板＆エンジニアモード切替",
        desc_ko: "AI 비서 작업 위임·칠판 현황판 & 엔지니어 모드 제어",
        desc_en: "Run AI Secretary mission & Chalkboard progress window",
        icon: "🖍",
    },
    SlashCommandDef {
        name: "routine",
        aliases: &[
            "routines",
            "schedule",
            "cron",
            "auto",
            "루틴",
            "예약",
            "스케줄",
            "ルーチン",
            "予定実行",
        ],
        takes_args: true,
        usage_ja: "/routine [on|off|run <id>|toggle <id>|set <id> <HH:MM>]",
        usage_ko: "/routine [on|off|run <id>|toggle <id>|set <id> <HH:MM>]",
        usage_en: "/routine [on|off|run <id>|toggle <id>|set <id> <HH:MM>]",
        desc_ja: "バックグラウンド予約AI秘書ルーチンの確認・切替・即時実行",
        desc_ko: "백그라운드 예약 AI 비서 루틴 확인·켜기/끄기·즉시 실행",
        desc_en: "Manage scheduled background AI Secretary routines",
        icon: "⏰",
    },
    SlashCommandDef {
        name: "organize",
        aliases: &[
            "org",
            "tidy",
            "sort",
            "cleanup",
            "폴더정리",
            "파일정리",
            "フォルダ整理",
            "ファイル整理",
        ],
        takes_args: true,
        usage_ja: "/organize [downloads|desktop|<path> [category|date]|apply|undo|history]",
        usage_ko: "/organize [downloads|desktop|<경로> [category|date]|apply|undo|history]",
        usage_en: "/organize [downloads|desktop|<path> [category|date]|apply|undo|history]",
        desc_ja: "ローカルフォルダ・文書整理秘書（ドライラン→承認→安全Undo）",
        desc_ko: "로컬 폴더·문서 정리 비서 (드라이런→승인→안전 Undo)",
        desc_en: "Local folder organizer with dry-run preview & 1-click Undo",
        icon: "🗂",
    },
    SlashCommandDef {
        name: "mcp",
        aliases: &[
            "mcphub",
            "hub",
            "bridge",
            "mcp허브",
            "외부툴",
            "mcpハブ",
            "外部ツール",
        ],
        takes_args: true,
        usage_ja: "/mcp [hub|discover|approve|cancel|add <id> <url>|allow <id> <tool>|call <id> <tool>]",
        usage_ko: "/mcp [hub|discover|approve|cancel|add <id> <url>|allow <id> <tool>|call <id> <tool>]",
        usage_en: "/mcp [hub|discover|approve|cancel|add <id> <url>|allow <id> <tool>|call <id> <tool>]",
        desc_ja: "外部ローカルMCPクライアントハブ（127.0.0.1許可リスト＆黒板承認）",
        desc_ko: "외부 로컬 MCP 클라이언트 허브 (127.0.0.1 화이트리스트·칠판 승인)",
        desc_en: "External local MCP client hub (loopback whitelist & Chalkboard gate)",
        icon: "🔌",
    },
    SlashCommandDef {
        name: "models",
        aliases: &[
            "model",
            "hw",
            "fit",
            "advisor",
            "ollama",
            "모델",
            "하드웨어",
            "적합",
            "モデル",
            "適合",
            "スペック",
        ],
        takes_args: true,
        usage_ja: "/models [status|preset|apply <model>]",
        usage_ko: "/models [status|preset|apply <모델명>]",
        usage_en: "/models [status|preset|apply <model>]",
        desc_ja: "PCスペック適合診断＆承認ローカルモデル推奨ハブ",
        desc_ko: "PC 하드웨어 적합성 진단 & 승인 로컬 모델 추천 허브",
        desc_en: "Offline PC hardware fit & approved local model advisor",
        icon: "🔍",
    },
    SlashCommandDef {
        name: "policy",
        aliases: &[
            "audit",
            "security",
            "sentinel",
            "정책",
            "보안",
            "감사",
            "ポリシー",
            "監査",
            "セキュリティ",
        ],
        takes_args: true,
        usage_ja: "/policy [hub|board|audit|revoke <key>|clear|export]",
        usage_ko: "/policy [hub|board|audit|revoke <키>|clear|export]",
        usage_en: "/policy [hub|board|audit|revoke <key>|clear|export]",
        desc_ja: "Sentinel 常時許可ポリシー管理＆シークレット保護監査ログ表示",
        desc_ko: "Sentinel 상시허가 정책 1클릭 관리 & 시크릿 마스킹 감사 로그",
        desc_en: "Manage Sentinel Always-Allow policies & secret-masked audit log",
        icon: "🛡",
    },
    SlashCommandDef {
        name: "prompt",
        aliases: &[
            "prompts",
            "tpl",
            "template",
            "macro",
            "프롬프트",
            "템플릿",
            "매크로",
            "プロンプト",
            "テンプレート",
            "定型文",
        ],
        takes_args: true,
        usage_ja: "/prompt [hub|list|run <id> [文]|copy <id> [文]|add <id> <題名> :: <本文>|del <id>]",
        usage_ko: "/prompt [hub|list|run <id> [텍스트]|copy <id> [텍스트]|add <id> <제목> :: <본문>|del <id>]",
        usage_en: "/prompt [hub|list|run <id> [text]|copy <id> [text]|add <id> <title> :: <body>|del <id>]",
        desc_ja: "再利用プロンプトテンプレート＆クリップボード連携マクロハブ（MCP prompts対応）",
        desc_ko: "재사용 프롬프트 템플릿 & 클립보드 매크로 허브 (MCP prompts 연동)",
        desc_en: "Reusable prompt templates & clipboard macro hub (MCP prompts)",
        icon: "✨",
    },
    SlashCommandDef {
        name: "memory",
        aliases: &[
            "mem",
            "memories",
            "vault",
            "remember",
            "interest",
            "interests",
            "기억",
            "메모리",
            "관심사",
            "記憶",
            "メモリ",
            "関心",
        ],
        takes_args: true,
        usage_ja: "/memory [hub|list|search <語句>|add <題名> :: <内容>|del <題名>|interests|export|clear]",
        usage_ko: "/memory [hub|list|search <어휘>|add <제목> :: <내용>|del <제목>|interests|export|clear]",
        usage_en: "/memory [hub|list|search <q>|add <title> :: <content>|del <title>|interests|export|clear]",
        desc_ja: "シェル別の長期記憶・会話関心事を一覧・検索・編集・Markdown出力",
        desc_ko: "셸별 장기 기억·대화 관심사 조회·검색·추가·삭제·Markdown 내보내기",
        desc_en: "Inspect, search, edit, or export per-shell persistent memories & interests",
        icon: "🧠",
    },
    SlashCommandDef {
        name: "workspace",
        aliases: &[
            "ws",
            "anchor",
            "project",
            "repo",
            "워크스페이스",
            "앵커",
            "프로젝트",
            "ワークスペース",
            "アンカー",
            "プロジェクト",
        ],
        takes_args: true,
        usage_ja: "/workspace [hub|list|pin <パス> [名前]|use <id>|note <メモ>|unpin <id>|scan|export]",
        usage_ko: "/workspace [hub|list|pin <경로> [이름]|use <id>|note <메모>|unpin <id>|scan|export]",
        usage_en: "/workspace [hub|list|pin <path> [name]|use <id>|note <text>|unpin <id>|scan|export]",
        desc_ja: "ローカルプロジェクトをコンテキストアンカー固定（AI会話・RAG・整理連携）",
        desc_ko: "로컬 프로젝트 폴더 컨텍스트 앵커 핀 고정 (AI 대화·RAG·폴더정리 연계)",
        desc_en: "Pin local project folders as active AI/RAG/Organizer context anchors",
        icon: "📌",
    },
    SlashCommandDef {
        name: "inbox",
        aliases: &[
            "notifications",
            "notif",
            "alerts",
            "digest",
            "인박스",
            "알림",
            "다이제스트",
            "インボックス",
            "通知",
            "ダイジェスト",
        ],
        takes_args: true,
        usage_ja: "/inbox [hub|board|unread|pending|done|error|digest|read <id|all>|pin <id>|clear]",
        usage_ko: "/inbox [hub|board|unread|pending|done|error|digest|read <id|all>|pin <id>|clear]",
        usage_en: "/inbox [hub|board|unread|pending|done|error|digest|read <id|all>|pin <id>|clear]",
        desc_ja: "バックグラウンド委任通知インボックス＆未確認ダイジェスト管理",
        desc_ko: "백그라운드 위임 알림 통합 인박스 & 미확인 완료 다이제스트 관리",
        desc_en: "Inspect background delegation alerts, unread digest & Chalkboard inbox",
        icon: "📥",
    },
    SlashCommandDef {
        name: "plan",
        aliases: &[
            "preflight",
            "steps",
            "checklist",
            "플랜",
            "계획",
            "체크리스트",
            "프리플라이트",
            "プラン",
            "計画",
        ],
        takes_args: true,
        usage_ja: "/plan [morning|clipboard|notes|wrapup|toggle <id>|add <step>|run|select_all|cancel|board]",
        usage_ko: "/plan [morning|clipboard|notes|wrapup|toggle <id>|add <단계>|run|select_all|cancel|board]",
        usage_en: "/plan [morning|clipboard|notes|wrapup|toggle <id>|add <step>|run|select_all|cancel|board]",
        desc_ja: "作業黒板の多段階委任プラン事前編集・ステップ個別スキップ＆選択実行",
        desc_ko: "작업 칠판 다단계 위임 플랜 프리플라이트 편집 & 단계별 건너뛰기·선택 실행",
        desc_en: "Stage, toggle skip/include per step & execute Chalkboard Preflight Plans",
        icon: "📝",
    },
    SlashCommandDef {
        name: "budget",
        aliases: &[
            "autonomy",
            "lease",
            "trust",
            "버짓",
            "자율성",
            "임시신뢰",
            "予算",
            "自律",
            "バジェット",
        ],
        takes_args: true,
        usage_ja: "/budget [status|safe|work|focus|grant <分> <回数> [low|med]|revoke|board]",
        usage_ko: "/budget [status|safe|work|focus|grant <분> <횟수> [low|med]|revoke|board]",
        usage_en: "/budget [status|safe|work|focus|grant <mins> <ops> [low|med]|revoke|board]",
        desc_ja: "Sentinel 自律性バジェット（時間・回数制限の一時信頼リース＆高リスク遮断）",
        desc_ko: "Sentinel 자율성 버짓 (시간·횟수 제한 일시 신뢰 리스 & 고위험 하드 서킷 브레이커)",
        desc_en: "Sentinel Autonomy Budget: scoped time/quota trust lease + High-risk Hard Circuit Breaker",
        icon: "⏱",
    },
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedSlashCommand {
    pub command: String,
    pub args: String,
    pub known: bool,
}

/// Returns true if the input starts with a slash command prefix (`/` followed by a non-space token or lone `/`).
pub fn is_slash_command(input: &str) -> bool {
    let trimmed = input.trim_start();
    trimmed.starts_with('/') && !trimmed.starts_with("//")
}

/// Strips Sakura Script control characters from untrusted command echo text.
pub fn sanitize_sakura_echo(text: &str, max_chars: usize) -> String {
    text.chars()
        .filter(|&c| c != '\\' && c != '\r' && c != '\n' && !c.is_control())
        .take(max_chars)
        .collect()
}

/// Zero-allocation ASCII case-insensitive substring check.
fn contains_ascii_ci(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle_lower.is_ascii() {
        haystack
            .as_bytes()
            .windows(needle_lower.len())
            .any(|w| w.eq_ignore_ascii_case(needle_lower.as_bytes()))
    } else {
        haystack.contains(needle_lower) || haystack.to_ascii_lowercase().contains(needle_lower)
    }
}

/// Resolves a canonical command definition by primary name or alias (case-insensitive, zero-alloc).
pub fn find_command_exact(token: &str) -> Option<&'static SlashCommandDef> {
    let norm = token.trim().trim_start_matches('/');
    if norm.is_empty() {
        return None;
    }
    SLASH_COMMANDS.iter().find(|def| {
        def.name.eq_ignore_ascii_case(norm)
            || def.aliases.iter().any(|al| al.eq_ignore_ascii_case(norm))
    })
}

/// Parses a `/command [args]` line into its canonical command name (if recognized) and trimmed arguments.
pub fn parse_slash_command(input: &str) -> Option<ParsedSlashCommand> {
    if !is_slash_command(input) {
        return None;
    }
    let clipped = if input.len() > MAX_SLASH_INPUT_BYTES {
        let mut end = MAX_SLASH_INPUT_BYTES;
        while end > 0 && !input.is_char_boundary(end) {
            end -= 1;
        }
        &input[..end]
    } else {
        input
    };
    let rest = clipped.trim_start().strip_prefix('/')?.trim();
    if rest.is_empty() {
        return Some(ParsedSlashCommand {
            command: "help".to_string(),
            args: String::new(),
            known: true,
        });
    }
    let mut split = rest.splitn(2, char::is_whitespace);
    let raw_cmd = split.next().unwrap_or("").trim();
    let raw_args = split.next().unwrap_or("").trim().to_string();

    if let Some(def) = find_command_exact(raw_cmd) {
        Some(ParsedSlashCommand {
            command: def.name.to_string(),
            args: raw_args,
            known: true,
        })
    } else {
        Some(ParsedSlashCommand {
            command: raw_cmd.to_ascii_lowercase(),
            args: raw_args,
            known: false,
        })
    }
}

/// Fuzzy-matches slash commands against partial user input (supports EN names + KO/JA/EN aliases & descriptions).
pub fn suggest_slash_commands(partial: &str, max_results: usize) -> Vec<&'static SlashCommandDef> {
    if max_results == 0 || !is_slash_command(partial) {
        return Vec::new();
    }
    let rest = partial.trim_start().strip_prefix('/').unwrap_or("");
    // Take only the command token before the first space for suggestion matching
    let token = rest
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();

    if token.is_empty() {
        return SLASH_COMMANDS.iter().take(max_results).collect();
    }

    let mut scored: Vec<(u8, usize, &'static SlashCommandDef)> = Vec::with_capacity(SLASH_COMMANDS.len());
    for (idx, def) in SLASH_COMMANDS.iter().enumerate() {
        let name = def.name;
        let score = if name == token {
            Some(0)
        } else if name.starts_with(&token) {
            Some(1)
        } else if def.aliases.iter().any(|al| al.eq_ignore_ascii_case(&token)) {
            Some(2)
        } else if def.aliases.iter().any(|al| al.starts_with(&token)) {
            Some(3)
        } else if name.contains(&token)
            || def.aliases.iter().any(|al| contains_ascii_ci(al, &token))
            || contains_ascii_ci(def.desc_ko, &token)
            || contains_ascii_ci(def.desc_ja, &token)
            || contains_ascii_ci(def.desc_en, &token)
        {
            Some(4)
        } else {
            None
        };
        if let Some(s) = score {
            scored.push((s, idx, def));
        }
    }
    scored.sort_by_key(|&(s, idx, _)| (s, idx));
    scored
        .into_iter()
        .take(max_results)
        .map(|(_, _, d)| d)
        .collect()
}

/// Autocompletes the command token when the user presses `Tab` in the Communicate input bar.
pub fn autocomplete_slash_input(partial: &str) -> Option<String> {
    if !is_slash_command(partial) {
        return None;
    }
    let rest = partial.trim_start().strip_prefix('/')?;
    // If user already typed arguments after space, don't clobber them
    if rest.contains(char::is_whitespace) {
        return None;
    }
    let matches = suggest_slash_commands(partial, 1);
    let top = matches.first()?;
    if top.takes_args {
        Some(format!("/{} ", top.name))
    } else {
        Some(format!("/{}", top.name))
    }
}

/// Formats a compact inline hint `(left_label, right_key_hint)` for the Communicate bar header
/// while typing a `/` command.
pub fn format_inline_hint(partial: &str, lang: UiLang) -> Option<(String, String)> {
    if !is_slash_command(partial) {
        return None;
    }
    let matches = suggest_slash_commands(partial, 4);
    let right = match lang {
        UiLang::Ja => "Tab補完 · Enter",
        UiLang::Ko => "Tab완성 · Enter",
        UiLang::En => "Tab · Enter",
    }
    .to_string();

    if let Some(top) = matches.first() {
        let extra = if matches.len() > 1 {
            format!(" (+{})", matches.len() - 1)
        } else {
            String::new()
        };
        let desc_short: String = top.desc(lang).chars().take(20).collect();
        let left = format!("{} /{} · {}{}", top.icon, top.name, desc_short, extra);
        Some((left, right))
    } else {
        let left = match lang {
            UiLang::Ja => "⚡ 一致なし · /help で一覧表示".to_string(),
            UiLang::Ko => "⚡ 일치 없음 · /help 로 전체 보기".to_string(),
            UiLang::En => "⚡ No match · type /help for list".to_string(),
        };
        Some((left, right))
    }
}

/// Builds a fast `\_q` clickable Slash Command Palette Sakura Script for the balloon.
pub fn build_slash_palette_script(lang: UiLang) -> String {
    let (hdr, sub) = match lang {
        UiLang::Ja => (
            "⚡ スラッシュコマンドパレット（入力欄で / 入力・Tab補完対応）",
            "クリックで即実行、または入力欄から /memo 内容・/pomo・/ambient 等を0ms実行！",
        ),
        UiLang::Ko => (
            "⚡ 슬래시 커맨드 팔레트 (입력창 / 입력·Tab 자동완성 지원)",
            "클릭으로 즉시 실행하거나 입력창에서 /memo 내용·/pomo·/ambient 등을 0ms 오프라인 실행!",
        ),
        UiLang::En => (
            "⚡ Slash Command Palette (type / + Tab autocomplete in chat bar)",
            "Click any action below or run /memo <text>, /pomo, /ambient offline in <5ms!",
        ),
    };
    let choices: &[(&str, &str, &str, &str)] = match lang {
        UiLang::Ja => &[
            ("🌅 /brief 朝ブリーフィング", "__slash_cmd_brief__", "🍅 /pomo 集中開始", "__slash_cmd_pomo__"),
            ("🎧 /ambient 環境音", "__slash_cmd_ambient__", "💖 /bond 絆・遊び", "__slash_cmd_bond__"),
            ("📝 /memo 付箋メモ", "__slash_cmd_memo__", "📥 /capture クリップ整理", "__slash_cmd_capture__"),
            ("📓 /diary ダイアリー", "__slash_cmd_diary__", "📌 /pins ピン一覧", "__slash_cmd_pins__"),
            ("📅 /calendar 予定", "__slash_cmd_calendar__", "🌙 /quiet おやすみ切替", "__slash_cmd_quiet__"),
            ("🗂 /backlog 履歴", "__slash_cmd_backlog__", "⚙ /settings 設定パネル", "__slash_cmd_settings__"),
        ],
        UiLang::Ko => &[
            ("🌅 /brief 아침 브리핑", "__slash_cmd_brief__", "🍅 /pomo 집중 시작", "__slash_cmd_pomo__"),
            ("🎧 /ambient 환경음", "__slash_cmd_ambient__", "💖 /bond 유대·놀이", "__slash_cmd_bond__"),
            ("📝 /memo 퀵 메모", "__slash_cmd_memo__", "📥 /capture 클립 정리", "__slash_cmd_capture__"),
            ("📓 /diary 다이어리", "__slash_cmd_diary__", "📌 /pins 핀 목록", "__slash_cmd_pins__"),
            ("📅 /calendar 일정", "__slash_cmd_calendar__", "🌙 /quiet 방해금지", "__slash_cmd_quiet__"),
            ("🗂 /backlog 발화기록", "__slash_cmd_backlog__", "⚙ /settings 설정 패널", "__slash_cmd_settings__"),
        ],
        UiLang::En => &[
            ("🌅 /brief Morning Briefing", "__slash_cmd_brief__", "🍅 /pomo Focus Timer", "__slash_cmd_pomo__"),
            ("🎧 /ambient Soundscape", "__slash_cmd_ambient__", "💖 /bond Bond & Games", "__slash_cmd_bond__"),
            ("📝 /memo Quick Memos", "__slash_cmd_memo__", "📥 /capture Brain Dump", "__slash_cmd_capture__"),
            ("📓 /diary Task Diary", "__slash_cmd_diary__", "📌 /pins Pinned Replies", "__slash_cmd_pins__"),
            ("📅 /calendar Agenda", "__slash_cmd_calendar__", "🌙 /quiet Quiet Mode", "__slash_cmd_quiet__"),
            ("🗂 /backlog History", "__slash_cmd_backlog__", "⚙ /settings Settings", "__slash_cmd_settings__"),
        ],
    };
    let mut out = format!("\\_q\\0\\s[5]{hdr}\\n{sub}\\n");
    for (l1, id1, l2, id2) in choices {
        out.push_str(&format!("\\q[{l1},{id1}]  \\q[{l2},{id2}]\\n"));
    }
    out.push_str("\\_q\\e");
    out
}

/// Builds a helpful offline response when an unrecognized `/command` is entered.
pub fn build_unknown_command_script(raw_cmd: &str, lang: UiLang) -> String {
    let safe = sanitize_sakura_echo(raw_cmd, 32);
    let suggestions = suggest_slash_commands(&format!("/{safe}"), 3);
    let hint_line = if suggestions.is_empty() {
        String::new()
    } else {
        let names: Vec<String> = suggestions
            .iter()
            .map(|d| format!("/{}", d.name))
            .collect();
        match lang {
            UiLang::Ja => format!("\\n近いコマンド: {}", names.join(" · ")),
            UiLang::Ko => format!("\\n비슷한 명령어: {}", names.join(" · ")),
            UiLang::En => format!("\\nDid you mean: {}", names.join(" · ")),
        }
    };
    match lang {
        UiLang::Ja => format!(
            "\\_q\\0\\s[1]未対応のスラッシュコマンド `/{safe}` だよ。{hint_line}\\n\\q[⚡ コマンド一覧 (/help),__slash_cmd_help__]\\_q\\e"
        ),
        UiLang::Ko => format!(
            "\\_q\\0\\s[1]알 수 없는 슬래시 명령어 `/{safe}` 예요.{hint_line}\\n\\q[⚡ 명령어 팔레트 (/help),__slash_cmd_help__]\\_q\\e"
        ),
        UiLang::En => format!(
            "\\_q\\0\\s[1]Unknown slash command `/{safe}`.{hint_line}\\n\\q[⚡ Open Palette (/help),__slash_cmd_help__]\\_q\\e"
        ),
    }
}

/// Serializes the full slash command catalog for HTTP `GET /api/commands` & MCP `nanikaai://commands`.
pub fn catalog_json(lang: UiLang) -> Value {
    let commands: Vec<Value> = SLASH_COMMANDS
        .iter()
        .map(|d| {
            json!({
                "name": d.name,
                "command": format!("/{}", d.name),
                "icon": d.icon,
                "takes_args": d.takes_args,
                "aliases": d.aliases,
                "usage": d.usage(lang),
                "description": d.desc(lang),
            })
        })
        .collect();
    json!({
        "ok": true,
        "count": commands.len(),
        "commands": commands,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_fuzzy_match_multilingual_commands() {
        assert!(is_slash_command("/pomo start"));
        assert!(is_slash_command("  /메모 우유 사기"));
        assert!(!is_slash_command("hello /pomo"));
        assert!(!is_slash_command("// comment"));

        let p = parse_slash_command("/포모 start").unwrap();
        assert!(p.known);
        assert_eq!(p.command, "pomo");
        assert_eq!(p.args, "start");

        let p_empty = parse_slash_command("/").unwrap();
        assert!(p_empty.known);
        assert_eq!(p_empty.command, "help");

        let p_unknown = parse_slash_command("/foobar test").unwrap();
        assert!(!p_unknown.known);
        assert_eq!(p_unknown.command, "foobar");

        let sugg = suggest_slash_commands("/am", 3);
        assert_eq!(sugg.first().map(|d| d.name), Some("ambient"));
        let sugg_ko = suggest_slash_commands("/환경", 3);
        assert_eq!(sugg_ko.first().map(|d| d.name), Some("ambient"));
    }

    #[test]
    fn autocomplete_and_inline_hint_formatting() {
        assert_eq!(autocomplete_slash_input("/po"), Some("/pomo ".to_string()));
        assert_eq!(autocomplete_slash_input("/br"), Some("/brief".to_string()));
        assert_eq!(autocomplete_slash_input("/memo buy milk"), None);
        assert_eq!(autocomplete_slash_input("hello"), None);

        let (left, right) = format_inline_hint("/po", UiLang::Ko).unwrap();
        assert!(left.contains("/pomo"));
        assert!(right.contains("Tab"));
    }

    #[test]
    fn palette_and_unknown_scripts_sanitize_sakura_tags() {
        let pal = build_slash_palette_script(UiLang::Ko);
        assert!(pal.contains("__slash_cmd_pomo__"));
        assert!(pal.contains("__slash_cmd_ambient__"));
        assert!(pal.contains("__slash_cmd_bond__"));

        let unk = build_unknown_command_script("evil\\s[9]\\q[x,y]", UiLang::En);
        assert!(!unk.contains("\\s[9]"));
        assert!(unk.contains("__slash_cmd_help__"));

        let cat = catalog_json(UiLang::Ja);
        assert_eq!(cat["ok"], true);
        assert_eq!(cat["count"], SLASH_COMMANDS.len());
    }
}
