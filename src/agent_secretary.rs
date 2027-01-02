use crate::focus_stats;
use crate::gui::TextRenderer;
use crate::i18n::UiLang;
use crate::local_rag;
use crate::morning_briefing;
use crate::quick_capture::{self, CaptureTarget};
use crate::shell_parser::RgbaBitmap;
use crate::task_diary;
use crate::wellness_guard;
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

pub const CHALKBOARD_LOGICAL_W: u32 = 680;
pub const CHALKBOARD_LOGICAL_H: u32 = 500;
pub const CHALKBOARD_MIN_W: u32 = 520;
pub const CHALKBOARD_MAX_W: u32 = 1200;
pub const CHALKBOARD_MIN_H: u32 = 400;
pub const CHALKBOARD_MAX_H: u32 = 860;
pub const MAX_AUDIT_ENTRIES: usize = 100;
pub const MAX_MISSION_HISTORY: usize = 20;
pub const MISSION_HISTORY_FILE: &str = "agent_missions.json";

pub const ENGINEER_SAKURA_SURFACE: i32 = 20;
pub const ENGINEER_UNYU_SURFACE: i32 = 14;

pub fn clamp_chalkboard_size(w: u32, h: u32) -> (u32, u32) {
    (
        w.clamp(CHALKBOARD_MIN_W, CHALKBOARD_MAX_W),
        h.clamp(CHALKBOARD_MIN_H, CHALKBOARD_MAX_H),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissionStatus {
    Idle,
    Running,
    WaitingApproval,
    Completed,
    Cancelled,
    Failed,
}

impl MissionStatus {
    pub fn is_active(self) -> bool {
        matches!(self, MissionStatus::Running | MissionStatus::WaitingApproval)
    }

    pub fn label(self, lang: UiLang) -> &'static str {
        match (self, lang) {
            (MissionStatus::Idle, UiLang::Ko) => "대기 중",
            (MissionStatus::Idle, UiLang::Ja) => "待機中",
            (MissionStatus::Idle, UiLang::En) => "Idle",
            (MissionStatus::Running, UiLang::Ko) => "작업 중",
            (MissionStatus::Running, UiLang::Ja) => "実行中",
            (MissionStatus::Running, UiLang::En) => "Running",
            (MissionStatus::WaitingApproval, UiLang::Ko) => "승인 대기",
            (MissionStatus::WaitingApproval, UiLang::Ja) => "承認待ち",
            (MissionStatus::WaitingApproval, UiLang::En) => "Awaiting OK",
            (MissionStatus::Completed, UiLang::Ko) => "완료",
            (MissionStatus::Completed, UiLang::Ja) => "完了",
            (MissionStatus::Completed, UiLang::En) => "Done",
            (MissionStatus::Cancelled, UiLang::Ko) => "취소됨",
            (MissionStatus::Cancelled, UiLang::Ja) => "中止",
            (MissionStatus::Cancelled, UiLang::En) => "Cancelled",
            (MissionStatus::Failed, UiLang::Ko) => "실패",
            (MissionStatus::Failed, UiLang::Ja) => "失敗",
            (MissionStatus::Failed, UiLang::En) => "Failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepPermission {
    ReadOnly,
    WriteLocal,
    ExternalCall,
}

impl StepPermission {
    pub fn requires_approval(self) -> bool {
        !matches!(self, StepPermission::ReadOnly)
    }

    pub fn badge(self, lang: UiLang) -> &'static str {
        match (self, lang) {
            (StepPermission::ReadOnly, UiLang::Ko) => "읽기 전용",
            (StepPermission::ReadOnly, UiLang::Ja) => "読取専用",
            (StepPermission::ReadOnly, UiLang::En) => "Read-only",
            (StepPermission::WriteLocal, UiLang::Ko) => "로컬 쓰기",
            (StepPermission::WriteLocal, UiLang::Ja) => "ローカル書込",
            (StepPermission::WriteLocal, UiLang::En) => "Local Write",
            (StepPermission::ExternalCall, UiLang::Ko) => "외부 연동",
            (StepPermission::ExternalCall, UiLang::Ja) => "外部連携",
            (StepPermission::ExternalCall, UiLang::En) => "External",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Pending,
    Running,
    WaitingApproval,
    Done,
    Skipped,
    Failed,
}

impl StepStatus {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pending" | "todo" | "queued" => Some(StepStatus::Pending),
            "running" | "in_progress" | "active" => Some(StepStatus::Running),
            "waiting_approval" | "waiting" | "approval" => Some(StepStatus::WaitingApproval),
            "done" | "completed" | "ok" | "pass" => Some(StepStatus::Done),
            "skipped" | "skip" | "rejected" | "cancelled" => Some(StepStatus::Skipped),
            "failed" | "error" | "fail" => Some(StepStatus::Failed),
            _ => None,
        }
    }

    pub fn chalk_glyph(self) -> &'static str {
        match self {
            StepStatus::Pending => "[ ]",
            StepStatus::Running => "[▶]",
            StepStatus::WaitingApproval => "[!]",
            StepStatus::Done => "[✓]",
            StepStatus::Skipped => "[-]",
            StepStatus::Failed => "[×]",
        }
    }

    pub fn chalk_color(self) -> [u8; 4] {
        match self {
            StepStatus::Pending => [206, 220, 212, 235],
            StepStatus::Running => [255, 232, 138, 255],
            StepStatus::WaitingApproval => [255, 174, 138, 255],
            StepStatus::Done => [156, 240, 186, 255],
            StepStatus::Skipped => [170, 186, 178, 220],
            StepStatus::Failed => [255, 146, 146, 255],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretaryPreset {
    #[default]
    MorningPrep,
    ClipboardTriage,
    KnowledgeAudit,
    DailyWrapup,
}

impl SecretaryPreset {
    pub const ALL: [SecretaryPreset; 4] = [
        SecretaryPreset::MorningPrep,
        SecretaryPreset::ClipboardTriage,
        SecretaryPreset::KnowledgeAudit,
        SecretaryPreset::DailyWrapup,
    ];

    pub fn id(self) -> &'static str {
        match self {
            SecretaryPreset::MorningPrep => "morning_prep",
            SecretaryPreset::ClipboardTriage => "clipboard_triage",
            SecretaryPreset::KnowledgeAudit => "knowledge_audit",
            SecretaryPreset::DailyWrapup => "daily_wrapup",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "morning" | "morning_prep" | "prep" | "아침" | "아침정리" | "朝" | "朝の整理" => {
                Some(SecretaryPreset::MorningPrep)
            }
            "clipboard"
            | "clip"
            | "clipboard_triage"
            | "triage"
            | "클립"
            | "클립정리"
            | "クリップ"
            | "クリップ整理" => Some(SecretaryPreset::ClipboardTriage),
            "notes"
            | "knowledge"
            | "knowledge_audit"
            | "rag"
            | "audit"
            | "노트"
            | "노트점검"
            | "ノート"
            | "ノート点検" => Some(SecretaryPreset::KnowledgeAudit),
            "wrapup"
            | "wrap"
            | "daily_wrapup"
            | "evening"
            | "마감"
            | "하루마감"
            | "締め"
            | "振り返り" => Some(SecretaryPreset::DailyWrapup),
            _ => None,
        }
    }

    pub fn chip_label(self, lang: UiLang) -> &'static str {
        match (self, lang) {
            (SecretaryPreset::MorningPrep, UiLang::Ko) => "☀ 아침 정리",
            (SecretaryPreset::MorningPrep, UiLang::Ja) => "☀ 朝の整理",
            (SecretaryPreset::MorningPrep, UiLang::En) => "☀ Morning",
            (SecretaryPreset::ClipboardTriage, UiLang::Ko) => "📥 클립 정리",
            (SecretaryPreset::ClipboardTriage, UiLang::Ja) => "📥 クリップ",
            (SecretaryPreset::ClipboardTriage, UiLang::En) => "📥 Clipboard",
            (SecretaryPreset::KnowledgeAudit, UiLang::Ko) => "📂 노트 점검",
            (SecretaryPreset::KnowledgeAudit, UiLang::Ja) => "📂 ノート点検",
            (SecretaryPreset::KnowledgeAudit, UiLang::En) => "📂 Notes",
            (SecretaryPreset::DailyWrapup, UiLang::Ko) => "🌙 하루 마감",
            (SecretaryPreset::DailyWrapup, UiLang::Ja) => "🌙 1日締め",
            (SecretaryPreset::DailyWrapup, UiLang::En) => "🌙 Wrap-up",
        }
    }

    pub fn title(self, lang: UiLang) -> &'static str {
        match (self, lang) {
            (SecretaryPreset::MorningPrep, UiLang::Ko) => "아침 일정·메모·건강 종합 정리",
            (SecretaryPreset::MorningPrep, UiLang::Ja) => "朝の予定・メモ・健康まとめ",
            (SecretaryPreset::MorningPrep, UiLang::En) => "Morning Prep & Priorities",
            (SecretaryPreset::ClipboardTriage, UiLang::Ko) => "클립보드 자동 분류·액션 추출",
            (SecretaryPreset::ClipboardTriage, UiLang::Ja) => "クリップボード自動仕分け",
            (SecretaryPreset::ClipboardTriage, UiLang::En) => "Clipboard Action Triage",
            (SecretaryPreset::KnowledgeAudit, UiLang::Ko) => "로컬 지식 폴더·노트 인덱스 점검",
            (SecretaryPreset::KnowledgeAudit, UiLang::Ja) => "ローカル知識ノート点検",
            (SecretaryPreset::KnowledgeAudit, UiLang::En) => "Local Knowledge Notes Audit",
            (SecretaryPreset::DailyWrapup, UiLang::Ko) => "오늘 집중·웰니스·할 일 하루 마감",
            (SecretaryPreset::DailyWrapup, UiLang::Ja) => "本日の集中・健康・タスク締め",
            (SecretaryPreset::DailyWrapup, UiLang::En) => "Daily Focus & Task Wrap-up",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MissionStep {
    pub id: usize,
    pub title: String,
    #[serde(default)]
    pub detail: String,
    pub permission: StepPermission,
    pub status: StepStatus,
    #[serde(default)]
    pub result: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalRiskLevel {
    Low,
    Medium,
    High,
}

impl ApprovalRiskLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            ApprovalRiskLevel::Low => "low",
            ApprovalRiskLevel::Medium => "medium",
            ApprovalRiskLevel::High => "high",
        }
    }

    pub fn short_code(self) -> &'static str {
        match self {
            ApprovalRiskLevel::Low => "LOW",
            ApprovalRiskLevel::Medium => "MED",
            ApprovalRiskLevel::High => "HIGH",
        }
    }

    pub fn label(self, lang: UiLang) -> &'static str {
        match (self, lang) {
            (ApprovalRiskLevel::Low, UiLang::Ko) => "안전·LOW",
            (ApprovalRiskLevel::Low, UiLang::Ja) => "低リスク·LOW",
            (ApprovalRiskLevel::Low, UiLang::En) => "LOW RISK",
            (ApprovalRiskLevel::Medium, UiLang::Ko) => "주의·MED",
            (ApprovalRiskLevel::Medium, UiLang::Ja) => "中リスク·MED",
            (ApprovalRiskLevel::Medium, UiLang::En) => "MED RISK",
            (ApprovalRiskLevel::High, UiLang::Ko) => "고위험·HIGH",
            (ApprovalRiskLevel::High, UiLang::Ja) => "高リスク·HIGH",
            (ApprovalRiskLevel::High, UiLang::En) => "HIGH RISK",
        }
    }

    pub fn pill_colors(self) -> ([u8; 4], [u8; 4]) {
        match self {
            ApprovalRiskLevel::Low => ([34, 122, 78, 245], [234, 255, 242, 255]),
            ApprovalRiskLevel::Medium => ([172, 110, 32, 245], [255, 248, 228, 255]),
            ApprovalRiskLevel::High => ([178, 48, 52, 245], [255, 238, 238, 255]),
        }
    }

    pub fn card_colors(self) -> ([u8; 4], [u8; 4]) {
        match self {
            ApprovalRiskLevel::Low => ([34, 60, 48, 224], [142, 236, 178, 215]),
            ApprovalRiskLevel::Medium => ([60, 48, 32, 228], [255, 198, 126, 220]),
            ApprovalRiskLevel::High => ([68, 34, 38, 234], [255, 134, 134, 232]),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDiffKind {
    Add,
    Modify,
    External,
    Context,
}

impl ApprovalDiffKind {
    pub fn prefix(self) -> char {
        match self {
            ApprovalDiffKind::Add => '+',
            ApprovalDiffKind::Modify => '~',
            ApprovalDiffKind::External => '!',
            ApprovalDiffKind::Context => '=',
        }
    }

    pub fn chalk_color(self) -> [u8; 4] {
        match self {
            ApprovalDiffKind::Add => [156, 242, 184, 250],
            ApprovalDiffKind::Modify => [152, 224, 255, 250],
            ApprovalDiffKind::External => [255, 174, 148, 250],
            ApprovalDiffKind::Context => [216, 230, 220, 235],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ApprovalDiffLine {
    pub kind: ApprovalDiffKind,
    pub text: String,
}

impl ApprovalDiffLine {
    pub fn new(kind: ApprovalDiffKind, raw: &str) -> Self {
        Self {
            kind,
            text: redact_agent_secrets(&clean_line(raw, 88)),
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let (kind, body) = if let Some(rest) = trimmed.strip_prefix("+ ") {
            (ApprovalDiffKind::Add, rest)
        } else if let Some(rest) = trimmed.strip_prefix('+') {
            (ApprovalDiffKind::Add, rest.trim_start())
        } else if let Some(rest) = trimmed.strip_prefix("~ ") {
            (ApprovalDiffKind::Modify, rest)
        } else if let Some(rest) = trimmed.strip_prefix('~') {
            (ApprovalDiffKind::Modify, rest.trim_start())
        } else if let Some(rest) = trimmed.strip_prefix("! ") {
            (ApprovalDiffKind::External, rest)
        } else if let Some(rest) = trimmed.strip_prefix('!') {
            (ApprovalDiffKind::External, rest.trim_start())
        } else if let Some(rest) = trimmed.strip_prefix("= ") {
            (ApprovalDiffKind::Context, rest)
        } else if let Some(rest) = trimmed.strip_prefix('=') {
            (ApprovalDiffKind::Context, rest.trim_start())
        } else if trimmed.contains("->") || trimmed.contains("→") {
            (ApprovalDiffKind::Modify, trimmed)
        } else {
            (ApprovalDiffKind::Add, trimmed)
        };
        let clean = redact_agent_secrets(&clean_line(body, 88));
        if clean.is_empty() {
            return None;
        }
        Some(Self { kind, text: clean })
    }

    pub fn formatted(&self) -> String {
        format!("{} {}", self.kind.prefix(), self.text)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ApprovalRiskAssessment {
    pub level: ApprovalRiskLevel,
    pub trust_score: u8,
    pub reversible: bool,
    pub scope_badge: String,
    pub reason: String,
    pub secret_redacted: bool,
    pub diff_lines: Vec<ApprovalDiffLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PendingApproval {
    pub step_id: usize,
    pub action_key: String,
    pub title: String,
    pub summary: String,
    pub permission: StepPermission,
    #[serde(default)]
    pub payload_preview: String,
    #[serde(default)]
    pub preview_lines: Vec<ApprovalDiffLine>,
    #[serde(default)]
    pub reversible: bool,
    #[serde(default)]
    pub target_scope: String,
}

/// Deterministic 100% Safe Rust Sentinel risk & inline diff preview assessor (`SPEC-AGT-07`).
pub fn assess_pending_approval(pend: &PendingApproval, lang: UiLang) -> ApprovalRiskAssessment {
    let key_low = pend.action_key.to_ascii_lowercase();
    let scope_low = pend.target_scope.to_ascii_lowercase();
    let mut diff_lines: Vec<ApprovalDiffLine> = pend
        .preview_lines
        .iter()
        .take(6)
        .map(|l| ApprovalDiffLine::new(l.kind, &l.text))
        .filter(|l| !l.text.is_empty())
        .collect();

    if diff_lines.is_empty() && !pend.payload_preview.trim().is_empty() {
        let raw_payload = redact_agent_secrets(pend.payload_preview.trim());
        let sep = if raw_payload.contains('\n') {
            '\n'
        } else if raw_payload.contains(" / ") {
            '/'
        } else {
            '\n'
        };
        if sep == '/' {
            for part in raw_payload.split(" / ").take(4) {
                let p = part.trim();
                if !p.is_empty() {
                    let kind = match pend.permission {
                        StepPermission::ExternalCall => ApprovalDiffKind::External,
                        StepPermission::ReadOnly => ApprovalDiffKind::Context,
                        StepPermission::WriteLocal => {
                            if p.contains("->") || p.contains("→") {
                                ApprovalDiffKind::Modify
                            } else {
                                ApprovalDiffKind::Add
                            }
                        }
                    };
                    diff_lines.push(ApprovalDiffLine::new(kind, p));
                }
            }
        } else {
            for line in raw_payload.lines().take(4) {
                if let Some(parsed) = ApprovalDiffLine::parse(line) {
                    let kind = if pend.permission == StepPermission::ExternalCall
                        && parsed.kind == ApprovalDiffKind::Add
                    {
                        ApprovalDiffKind::External
                    } else {
                        parsed.kind
                    };
                    diff_lines.push(ApprovalDiffLine {
                        kind,
                        text: parsed.text,
                    });
                }
            }
        }
    }
    if diff_lines.is_empty() {
        let fallback_kind = match pend.permission {
            StepPermission::ExternalCall => ApprovalDiffKind::External,
            StepPermission::WriteLocal => ApprovalDiffKind::Modify,
            StepPermission::ReadOnly => ApprovalDiffKind::Context,
        };
        diff_lines.push(ApprovalDiffLine::new(
            fallback_kind,
            &format!("{}: {}", pend.action_key, pend.title),
        ));
    }

    let secret_redacted = pend.payload_preview.contains("[REDACTED]")
        || pend.summary.contains("[REDACTED]")
        || diff_lines.iter().any(|l| l.text.contains("[REDACTED]"));

    let is_destructive_key = key_low.contains("delete")
        || key_low.contains("remove")
        || key_low.contains("rm_")
        || key_low.contains("shell")
        || key_low.contains("exec");
    let is_external = pend.permission == StepPermission::ExternalCall
        || key_low.contains("mcp")
        || key_low.contains("external")
        || key_low.contains("http")
        || scope_low.contains("external")
        || scope_low.contains("mcp");
    let is_clipboard_only =
        key_low == "daily_wrapup_export" || scope_low == "clipboard";
    let reversible = pend.reversible
        || key_low == "folder_organize"
        || key_low == "daily_wrapup_export"
        || key_low == "morning_prep_diary";

    let (mut level, mut trust_score): (ApprovalRiskLevel, i32) = if is_external || is_destructive_key
    {
        (ApprovalRiskLevel::High, if is_destructive_key { 38 } else { 48 })
    } else if pend.permission == StepPermission::ReadOnly || is_clipboard_only {
        (ApprovalRiskLevel::Low, 92)
    } else if reversible {
        (ApprovalRiskLevel::Medium, 80)
    } else {
        (ApprovalRiskLevel::Medium, 72)
    };

    if secret_redacted {
        trust_score -= 12;
        if level == ApprovalRiskLevel::Low {
            level = ApprovalRiskLevel::Medium;
        }
    }
    let trust_score = trust_score.clamp(15, 98) as u8;

    let scope_badge = if is_external {
        match lang {
            UiLang::Ko => "🌐 127.0.0.1 MCP".to_string(),
            UiLang::Ja => "🌐 127.0.0.1 MCP".to_string(),
            UiLang::En => "🌐 Local MCP".to_string(),
        }
    } else if is_clipboard_only {
        match lang {
            UiLang::Ko => "📋 클립보드만".to_string(),
            UiLang::Ja => "📋 クリップボード".to_string(),
            UiLang::En => "📋 Clipboard".to_string(),
        }
    } else if reversible {
        match lang {
            UiLang::Ko => "↩ Undo 가능".to_string(),
            UiLang::Ja => "↩ Undo可能".to_string(),
            UiLang::En => "↩ Reversible".to_string(),
        }
    } else {
        match lang {
            UiLang::Ko => "💾 로컬 쓰기".to_string(),
            UiLang::Ja => "💾 ローカル書込".to_string(),
            UiLang::En => "💾 Local Write".to_string(),
        }
    };

    let reason = if is_destructive_key {
        match lang {
            UiLang::Ko => "삭제·실행 계열 작업: 승인 전 대상 항목을 반드시 확인하세요.".to_string(),
            UiLang::Ja => "削除・実行系操作のため承認前に対象を必ず確認してください。".to_string(),
            UiLang::En => "Destructive or execution action: inspect target carefully before allowing.".to_string(),
        }
    } else if is_external {
        match lang {
            UiLang::Ko => "외부 로컬 MCP(127.0.0.1) 도구 호출: 인자와 허용 목록을 확인하세요.".to_string(),
            UiLang::Ja => "外部ローカルMCP(127.0.0.1)呼出：引数と許可リストを確認してください。".to_string(),
            UiLang::En => "External loopback MCP tool call: verify arguments and whitelist boundary.".to_string(),
        }
    } else if secret_redacted {
        match lang {
            UiLang::Ko => "민감 토큰이 [REDACTED]로 자동 마스킹되었습니다. 안전 확인 후 승인하세요.".to_string(),
            UiLang::Ja => "機密トークンを[REDACTED]へ自動マスク済み。内容確認後に承認してください。".to_string(),
            UiLang::En => "Sensitive tokens were auto-masked to [REDACTED]; review diff before approving.".to_string(),
        }
    } else if is_clipboard_only {
        match lang {
            UiLang::Ko => "디스크 파일 변경 없이 클립보드 출력만 수행하는 저위험 작업입니다.".to_string(),
            UiLang::Ja => "ディスク書込なしでクリップボード出力のみ行う低リスク操作です。".to_string(),
            UiLang::En => "Low-risk clipboard export with zero disk mutation.".to_string(),
        }
    } else if reversible {
        match lang {
            UiLang::Ko => "로컬 변경 후에도 감사 기록과 되돌리기(Undo)로 안전 복원 가능합니다.".to_string(),
            UiLang::Ja => "ローカル変更後も監査ログ・Undo履歴から安全に復元できます。".to_string(),
            UiLang::En => "Reversible local change backed by audit trail / 1-click Undo.".to_string(),
        }
    } else {
        match lang {
            UiLang::Ko => "로컬 저장소에 기록되며 모든 내역이 감사 로그에 남습니다.".to_string(),
            UiLang::Ja => "ローカル保存先へ記録され、全操作が監査ログへ保存されます。".to_string(),
            UiLang::En => "Writes to local store with full secret-masked audit logging.".to_string(),
        }
    };

    ApprovalRiskAssessment {
        level,
        trust_score,
        reversible,
        scope_badge,
        reason,
        secret_redacted,
        diff_lines,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuditEntry {
    pub timestamp: String,
    pub mission_title: String,
    pub action_key: String,
    pub decision: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentMission {
    pub id: String,
    #[serde(default)]
    pub preset_id: Option<String>,
    pub title: String,
    pub status: MissionStatus,
    pub started_at: String,
    pub updated_at: String,
    pub steps: Vec<MissionStep>,
    #[serde(default)]
    pub pending_approval: Option<PendingApproval>,
    #[serde(default)]
    pub summary_lines: Vec<String>,
}

impl Default for AgentMission {
    fn default() -> Self {
        Self {
            id: "idle".to_string(),
            preset_id: None,
            title: String::new(),
            status: MissionStatus::Idle,
            started_at: String::new(),
            updated_at: String::new(),
            steps: Vec::new(),
            pending_approval: None,
            summary_lines: Vec::new(),
        }
    }
}

impl AgentMission {
    pub fn completed_count(&self) -> usize {
        self.steps
            .iter()
            .filter(|s| matches!(s.status, StepStatus::Done | StepStatus::Skipped))
            .count()
    }

    pub fn progress_pct(&self) -> u32 {
        if self.steps.is_empty() {
            return 0;
        }
        ((self.completed_count() as f64 / self.steps.len() as f64) * 100.0).round() as u32
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct AgentPolicyFile {
    #[serde(default)]
    always_allowed: BTreeSet<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AgentMissionHistoryFile {
    #[serde(default)]
    missions: Vec<AgentMission>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentBoardSnapshot {
    pub mission: AgentMission,
    pub engineer_mode_auto: bool,
    pub recent_audit: Vec<AuditEntry>,
    pub always_allowed: Vec<String>,
    #[serde(default)]
    pub history_count: usize,
    #[serde(default)]
    pub history_index: Option<usize>,
    #[serde(default)]
    pub viewing_history: bool,
    #[serde(default)]
    pub history_pos: usize,
    #[serde(default)]
    pub history_total: usize,
    #[serde(default)]
    pub security_view: bool,
    #[serde(default)]
    pub audit_total: usize,
    #[serde(default)]
    pub redacted_audit_count: usize,
    #[serde(default)]
    pub inbox_view: bool,
    #[serde(default)]
    pub inbox_unread_only: bool,
    #[serde(default)]
    pub inbox_unread_count: usize,
    #[serde(default)]
    pub inbox_pending_count: usize,
    #[serde(default)]
    pub inbox_items: Vec<crate::agent_inbox::InboxEntry>,
    #[serde(default)]
    pub plan_view: bool,
    #[serde(default)]
    pub preflight_plan: Option<crate::agent_plan::PreflightPlan>,
    #[serde(default)]
    pub budget_view: bool,
    #[serde(default)]
    pub budget: crate::agent_budget::BudgetSnapshot,
}

#[derive(Debug, Clone)]
enum DeferredWriteOp {
    CommitDiary {
        title: String,
        tasks: Vec<String>,
    },
    CommitQuickCapture {
        raw_text: String,
        title: String,
    },
    ExportWrapupMarkdown {
        markdown: String,
    },
    GenericAck {
        ok_note: String,
    },
}

#[derive(Default)]
struct AgentRuntime {
    mission: AgentMission,
    deferred_op: Option<DeferredWriteOp>,
    audit: Vec<AuditEntry>,
    always_allowed: BTreeSet<String>,
    history: Vec<AgentMission>,
    history_cursor: Option<usize>,
    security_view: bool,
    inbox_view: bool,
    inbox_unread_only: bool,
    plan_view: bool,
    preflight_plan: Option<crate::agent_plan::PreflightPlan>,
    budget_view: bool,
    storage_dir: Option<PathBuf>,
    last_exported_markdown: Option<String>,
    seq: u64,
}

fn sanitize_mission_for_archive(src: &AgentMission) -> AgentMission {
    let mut m = src.clone();
    m.title = redact_agent_secrets(&clean_line(&m.title, 120));
    m.pending_approval = None;
    for s in &mut m.steps {
        s.title = redact_agent_secrets(&clean_line(&s.title, 120));
        s.detail = redact_agent_secrets(&clean_line(&s.detail, 140));
        s.result = redact_agent_secrets(&clean_line(&s.result, 140));
    }
    for line in &mut m.summary_lines {
        *line = redact_agent_secrets(&clean_line(line, 180));
    }
    m
}

impl AgentRuntime {
    fn live_is_head_of_history(&self) -> bool {
        self.history
            .first()
            .is_some_and(|h| !h.id.is_empty() && h.id == self.mission.id)
    }

    fn effective_history_position(&self) -> (usize, usize) {
        let total = self.history.len();
        if total == 0 {
            return (0, 0);
        }
        match self.history_cursor {
            Some(idx) if idx < total => (idx + 1, total),
            _ => {
                if self.live_is_head_of_history() || self.mission.status == MissionStatus::Idle {
                    (1, total)
                } else {
                    (0, total)
                }
            }
        }
    }

    fn snapshot(&self) -> AgentBoardSnapshot {
        let (active_mission, viewing_history, valid_idx) = match self.history_cursor {
            Some(idx) if idx < self.history.len() => (self.history[idx].clone(), true, Some(idx)),
            _ => (self.mission.clone(), false, None),
        };
        let (history_pos, history_total) = self.effective_history_position();
        let redacted_audit_count = self
            .audit
            .iter()
            .filter(|a| {
                a.detail.contains("[REDACTED")
                    || a.mission_title.contains("[REDACTED")
            })
            .count();
        let inbox_store = crate::agent_inbox::current_global_inbox_snapshot();
        let inbox_unread_count = inbox_store.items.iter().filter(|i| !i.read).count();
        let inbox_pending_count = inbox_store
            .items
            .iter()
            .filter(|i| !i.read && i.severity == crate::agent_inbox::InboxSeverity::PendingApproval)
            .count();
        let inbox_items: Vec<crate::agent_inbox::InboxEntry> =
            inbox_store.items.into_iter().take(12).collect();
        AgentBoardSnapshot {
            mission: active_mission,
            engineer_mode_auto: self.mission.status.is_active(),
            recent_audit: self.audit.iter().take(6).cloned().collect(),
            always_allowed: self.always_allowed.iter().cloned().collect(),
            history_count: self.history.len(),
            history_index: valid_idx,
            viewing_history,
            history_pos,
            history_total,
            security_view: self.security_view,
            audit_total: self.audit.len(),
            redacted_audit_count,
            inbox_view: self.inbox_view,
            inbox_unread_only: self.inbox_unread_only,
            inbox_unread_count,
            inbox_pending_count,
            inbox_items,
            plan_view: self.plan_view,
            preflight_plan: self.preflight_plan.clone(),
            budget_view: self.budget_view,
            budget: crate::agent_budget::current_global_budget_snapshot(),
        }
    }

    fn archive_current_if_meaningful(&mut self) {
        if self.mission.status == MissionStatus::Idle
            || self.mission.title.trim().is_empty()
            || self.mission.steps.is_empty()
        {
            return;
        }
        let archived = sanitize_mission_for_archive(&self.mission);
        self.history.retain(|h| h.id != archived.id);
        self.history.insert(0, archived);
        self.history.truncate(MAX_MISSION_HISTORY);
        if let Some(ref dir) = self.storage_dir {
            let _ = save_mission_history_to(dir, &self.history);
        }
    }

    fn set_new_mission(&mut self, new_mission: AgentMission) {
        self.archive_current_if_meaningful();
        self.mission = new_mission;
        self.history_cursor = None;
        self.security_view = false;
        self.plan_view = false;
        self.budget_view = false;
        if matches!(
            self.mission.status,
            MissionStatus::Completed | MissionStatus::Cancelled | MissionStatus::Failed
        ) {
            self.archive_current_if_meaningful();
        }
    }

    fn record_audit(&mut self, action_key: &str, decision: &str, detail: &str) {
        let entry = AuditEntry {
            timestamp: now_stamp(),
            mission_title: redact_agent_secrets(&self.mission.title),
            action_key: clean_line(action_key, 48),
            decision: clean_line(decision, 24),
            detail: redact_agent_secrets(&clean_line(detail, 140)),
        };
        self.audit.insert(0, entry);
        self.audit.truncate(MAX_AUDIT_ENTRIES);
        if let Some(ref dir) = self.storage_dir {
            let _ = save_audit_log_to(dir, &self.audit);
        }
    }

    fn save_policy(&self) {
        if let Some(ref dir) = self.storage_dir {
            let _ = save_policy_to(dir, &self.always_allowed);
        }
    }
}

fn global_agent_slot() -> &'static Mutex<AgentRuntime> {
    static SLOT: OnceLock<Mutex<AgentRuntime>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(AgentRuntime::default()))
}

/// Serializes parallel unit/integration tests that mutate the global Chalkboard singleton.
#[doc(hidden)]
pub fn acquire_test_lock() -> std::sync::MutexGuard<'static, ()> {
    static GUARD: OnceLock<Mutex<()>> = OnceLock::new();
    GUARD
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

type AgentChangeCallback = Arc<dyn Fn(bool) + Send + Sync>;

fn global_agent_callback() -> &'static Mutex<Option<AgentChangeCallback>> {
    static CB: OnceLock<Mutex<Option<AgentChangeCallback>>> = OnceLock::new();
    CB.get_or_init(|| Mutex::new(None))
}

pub fn set_agent_change_callback(cb: AgentChangeCallback) {
    if let Ok(mut g) = global_agent_callback().lock() {
        *g = Some(cb);
    }
}

fn notify_agent_changed(open_board: bool) {
    let cb = global_agent_callback()
        .lock()
        .ok()
        .and_then(|g| g.clone());
    if let Some(f) = cb {
        f(open_board);
    }
}

fn now_stamp() -> String {
    Local::now().format("%Y-%m-%d %H:%M").to_string()
}

fn clean_line(raw: &str, max_chars: usize) -> String {
    let single: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = single.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_chars(&trimmed, max_chars)
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Mask API keys, bearer tokens, private keys, and credentials so secrets never appear on the Chalkboard or audit logs.
pub fn redact_agent_secrets(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for (idx, line) in raw.lines().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let lower = line.to_ascii_lowercase();
        if lower.contains("-----begin")
            || lower.contains("private key")
            || lower.contains("authorization: bearer")
            || lower.contains("api_key=")
            || lower.contains("password=")
        {
            out.push_str("[REDACTED_SECRET]");
            continue;
        }
        for (w_idx, tok) in line.split_whitespace().enumerate() {
            if w_idx > 0 {
                out.push(' ');
            }
            if looks_like_secret_token(tok) {
                out.push_str("[REDACTED]");
            } else {
                out.push_str(tok);
            }
        }
    }
    out
}

fn has_secret_prefix(candidate: &str) -> bool {
    let clean =
        candidate.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | ';' | ')' | '(' | '`'));
    if clean.len() < 12 {
        return false;
    }
    clean.starts_with("sk-")
        || clean.starts_with("AIza")
        || clean.starts_with("ghp_")
        || clean.starts_with("gho_")
        || clean.starts_with("github_pat_")
        || clean.starts_with("xoxb-")
        || clean.starts_with("xoxp-")
        || clean.starts_with("AKIA")
}

fn looks_like_secret_token(tok: &str) -> bool {
    if has_secret_prefix(tok) {
        return true;
    }
    if let Some((_, rhs)) = tok.split_once('=') {
        if has_secret_prefix(rhs) {
            return true;
        }
    }
    if let Some((_, rhs)) = tok.split_once(':') {
        if has_secret_prefix(rhs) {
            return true;
        }
    }
    false
}

pub fn load_audit_log_from(dir: &Path) -> Vec<AuditEntry> {
    let path = dir.join("agent_audit.json");
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut list: Vec<AuditEntry> = serde_json::from_str(&raw).unwrap_or_default();
    list.truncate(MAX_AUDIT_ENTRIES);
    list
}

pub fn save_audit_log_to(dir: &Path, audit: &[AuditEntry]) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("create agent dir failed: {e}"))?;
    let trimmed: Vec<&AuditEntry> = audit.iter().take(MAX_AUDIT_ENTRIES).collect();
    let payload = serde_json::to_string_pretty(&trimmed)
        .map_err(|e| format!("serialize agent audit failed: {e}"))?;
    write_atomic_if_changed(&dir.join("agent_audit.json"), payload.as_bytes())
}

pub fn load_policy_from(dir: &Path) -> BTreeSet<String> {
    let path = dir.join("agent_policy.json");
    let Ok(raw) = fs::read_to_string(path) else {
        return BTreeSet::new();
    };
    serde_json::from_str::<AgentPolicyFile>(&raw)
        .map(|p| p.always_allowed)
        .unwrap_or_default()
}

pub fn save_policy_to(dir: &Path, always_allowed: &BTreeSet<String>) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("create agent dir failed: {e}"))?;
    let payload = serde_json::to_string_pretty(&AgentPolicyFile {
        always_allowed: always_allowed.clone(),
    })
    .map_err(|e| format!("serialize agent policy failed: {e}"))?;
    write_atomic_if_changed(&dir.join("agent_policy.json"), payload.as_bytes())
}

fn write_atomic_if_changed(dst: &Path, data: &[u8]) -> Result<(), String> {
    if fs::read(dst).ok().as_deref() == Some(data) {
        return Ok(());
    }
    let tmp = dst.with_extension("json.tmp");
    fs::write(&tmp, data).map_err(|e| format!("write tmp failed: {e}"))?;
    if fs::rename(&tmp, dst).is_err() {
        let _ = fs::remove_file(dst);
        fs::rename(&tmp, dst).map_err(|e| format!("commit atomic file failed: {e}"))?;
    }
    Ok(())
}

pub fn load_mission_history_from(dir: &Path) -> Vec<AgentMission> {
    let path = dir.join(MISSION_HISTORY_FILE);
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let mut items = serde_json::from_str::<AgentMissionHistoryFile>(&raw)
        .map(|f| f.missions)
        .unwrap_or_default();
    items.truncate(MAX_MISSION_HISTORY);
    for m in &mut items {
        *m = sanitize_mission_for_archive(m);
    }
    items
}

pub fn save_mission_history_to(dir: &Path, history: &[AgentMission]) -> Result<bool, String> {
    fs::create_dir_all(dir).map_err(|e| format!("create agent dir failed: {e}"))?;
    let mut list: Vec<AgentMission> = history
        .iter()
        .take(MAX_MISSION_HISTORY)
        .map(sanitize_mission_for_archive)
        .collect();
    list.truncate(MAX_MISSION_HISTORY);
    let payload = serde_json::to_string_pretty(&AgentMissionHistoryFile { missions: list })
        .map_err(|e| format!("serialize agent mission history failed: {e}"))?;
    let path = dir.join(MISSION_HISTORY_FILE);
    if fs::read(&path).ok().as_deref() == Some(payload.as_bytes()) {
        return Ok(false);
    }
    write_atomic_if_changed(&path, payload.as_bytes())?;
    Ok(true)
}

/// Configure `~/.nanikaai` storage directory and load persisted audit log, always-allowed policy, and mission history.
pub fn set_agent_storage_dir(dir: PathBuf) {
    crate::agent_budget::init_global_budget(&dir);
    let audit = load_audit_log_from(&dir);
    let policy = load_policy_from(&dir);
    let history = load_mission_history_from(&dir);
    let draft_plan = crate::agent_plan::load_plan_draft_from(&dir);
    let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
    g.storage_dir = Some(dir);
    g.audit = audit;
    g.always_allowed = policy;
    g.history = history;
    g.history_cursor = None;
    g.preflight_plan = draft_plan;
    g.plan_view = false;
    g.budget_view = false;
}

/// Step through persisted Chalkboard mission history (`delta > 0` = older, `delta < 0` = newer / Live).
pub fn step_mission_history(delta: isize) -> AgentBoardSnapshot {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        let len = g.history.len();
        if len == 0 || delta == 0 {
            g.snapshot()
        } else {
            let live_is_head = g.live_is_head_of_history();
            let cur = g.history_cursor;
            if delta > 0 {
                // Move to older archived mission
                let next_idx = match cur {
                    None => {
                        if live_is_head && len > 1 {
                            1
                        } else {
                            0
                        }
                    }
                    Some(i) => (i + delta as usize).min(len - 1),
                };
                if next_idx == 0 && live_is_head && cur.is_none() {
                    g.history_cursor = Some(0);
                } else {
                    g.history_cursor = Some(next_idx);
                }
            } else {
                // Move to newer archived mission or back to Live
                let step = delta.unsigned_abs();
                match cur {
                    None => {}
                    Some(i) => {
                        if i < step || (live_is_head && i <= step) {
                            g.history_cursor = None;
                        } else {
                            g.history_cursor = Some(i - step);
                        }
                    }
                }
            }
            g.snapshot()
        }
    };
    notify_agent_changed(false);
    snap
}

/// Select a specific archived mission by 0-based index (`None` returns to Live view).
pub fn select_mission_history(index: Option<usize>) -> Result<AgentBoardSnapshot, String> {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        match index {
            None => g.history_cursor = None,
            Some(idx) => {
                if idx >= g.history.len() {
                    return Err(format!(
                        "Mission history index {} out of range (total: {}).",
                        idx,
                        g.history.len()
                    ));
                }
                g.history_cursor = Some(idx);
            }
        }
        g.snapshot()
    };
    notify_agent_changed(false);
    Ok(snap)
}

/// Compact JSON summary of up to 20 archived Chalkboard missions (newest first).
pub fn list_mission_history_summaries() -> Vec<Value> {
    let g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
    g.history
        .iter()
        .enumerate()
        .map(|(idx, m)| {
            json!({
                "index": idx,
                "id": m.id,
                "preset_id": m.preset_id,
                "title": m.title,
                "status": m.status,
                "started_at": m.started_at,
                "updated_at": m.updated_at,
                "completed_steps": m.completed_count(),
                "total_steps": m.steps.len(),
                "progress_pct": m.progress_pct(),
            })
        })
        .collect()
}

pub fn clear_mission_history() -> AgentBoardSnapshot {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.history.clear();
        g.history_cursor = None;
        if let Some(ref dir) = g.storage_dir {
            let _ = save_mission_history_to(dir, &g.history);
        }
        g.record_audit("history_clear", "cleared", "agent_missions.json");
        g.snapshot()
    };
    notify_agent_changed(false);
    snap
}

/// Concise zero-gap Sakura Script balloon overview of recent Chalkboard mission history.
pub fn build_mission_history_balloon_script(lang: UiLang) -> String {
    let g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
    let total = g.history.len();
    let esc = morning_briefing::escape_sakura_plain;
    if total == 0 {
        return match lang {
            UiLang::Ko => "\\_q\\0\\s[20]📜 칠판 미션 이력이 아직 없어요. 비서 프리셋이나 /do로 작업을 실행하면 최대 20건까지 자동 저장돼요!\\q[🖍 칠판 열기,__agent_open_board__]\\_q\\e".to_string(),
            UiLang::Ja => "\\_q\\0\\s[20]📜 黒板ミッション履歴はまだありません。秘書プリセットや /do 実行で最大20件まで自動保存されます！\\q[🖍 黒板を開く,__agent_open_board__]\\_q\\e".to_string(),
            UiLang::En => "\\_q\\0\\s[20]📜 No Chalkboard mission history yet. Completed missions are saved automatically (up to 20)!\\q[🖍 Open Chalkboard,__agent_open_board__]\\_q\\e".to_string(),
        };
    }
    let mut out = match lang {
        UiLang::Ko => format!(
            "\\_q\\0\\s[20]📜 칠판 미션 히스토리 ({total}건 저장 · 최대 {MAX_MISSION_HISTORY}건)\\n칠판 상단 [◀]/[▶]으로 언제든 이전 리포트를 열람·복사할 수 있어요."
        ),
        UiLang::Ja => format!(
            "\\_q\\0\\s[20]📜 黒板ミッション履歴（{total}件保存・最大{MAX_MISSION_HISTORY}件）\\n黒板上部の [◀]/[▶] からいつでも過去レポートを再閲覧・コピーできます。"
        ),
        UiLang::En => format!(
            "\\_q\\0\\s[20]📜 Chalkboard Mission History ({total} saved · max {MAX_MISSION_HISTORY})\\nUse [◀]/[▶] on the Chalkboard header to browse & copy past reports."
        ),
    };
    for (idx, m) in g.history.iter().take(3).enumerate() {
        let lbl = esc(&truncate_chars(&m.title, 24))
            .replace('[', "(")
            .replace(']', ")");
        let st = m.status.label(lang);
        out.push_str(&format!(
            "\\q[#{idx_disp} ({st}) {lbl},__agent_hist_{idx}__]",
            idx_disp = idx + 1
        ));
    }
    match lang {
        UiLang::Ko => out.push_str("\\q[🖍 칠판 열기,__agent_open_board__]\\_q\\1\\s[14]지난 작업 결과도 바로 다시 꺼내 볼 수 있어요!\\e"),
        UiLang::Ja => out.push_str("\\q[🖍 黒板を開く,__agent_open_board__]\\_q\\1\\s[14]過去の作業レポートもすぐ見返せるよ！\\e"),
        UiLang::En => out.push_str("\\q[🖍 Open Chalkboard,__agent_open_board__]\\_q\\1\\s[14]Reopen and copy any past report in 1 click!\\e"),
    }
    out
}

pub fn current_agent_snapshot() -> AgentBoardSnapshot {
    let g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
    g.snapshot()
}

pub fn take_last_exported_markdown() -> Option<String> {
    let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
    g.last_exported_markdown.take()
}

pub fn clear_always_allowed_policy(action_key: Option<&str>) -> AgentBoardSnapshot {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(k) = action_key.map(str::trim).filter(|s| !s.is_empty()) {
            g.always_allowed.remove(k);
        } else {
            g.always_allowed.clear();
        }
        g.save_policy();
        g.record_audit("policy_reset", "cleared", action_key.unwrap_or("all"));
        g.snapshot()
    };
    notify_agent_changed(false);
    snap
}

/// Human-friendly localized label and risk tier (`"write_local"` or `"external_call"`) for a Sentinel policy key.
pub fn describe_policy_action_key(action_key: &str, lang: UiLang) -> (String, &'static str) {
    match action_key.trim() {
        "diary_sync" | "morning_prep_commit" => (
            match lang {
                UiLang::Ko => "아침 정리 → 태스크 다이어리 자동 반영".to_string(),
                UiLang::Ja => "朝の整理 → タスクダイアリー自動反映".to_string(),
                UiLang::En => "Morning Prep → Auto-sync Task Diary".to_string(),
            },
            "write_local",
        ),
        "clipboard_triage_apply" | "quick_capture_apply" => (
            match lang {
                UiLang::Ko => "클립보드 자동 분류 → 다이어리·메모 저장".to_string(),
                UiLang::Ja => "クリップボード仕分け → ダイアリー・メモ保存".to_string(),
                UiLang::En => "Clipboard Triage → Save to Diary & Memos".to_string(),
            },
            "write_local",
        ),
        "daily_wrapup_export" | "wrapup_export" => (
            match lang {
                UiLang::Ko => "하루 마감 리포트 → Markdown 내보내기".to_string(),
                UiLang::Ja => "1日の締めレポート → Markdown出力".to_string(),
                UiLang::En => "Daily Wrap-up → Export Markdown Report".to_string(),
            },
            "write_local",
        ),
        "folder_organize_apply" => (
            match lang {
                UiLang::Ko => "로컬 폴더 정리 → 파일 이동 적용".to_string(),
                UiLang::Ja => "ローカルフォルダ整理 → ファイル移動適用".to_string(),
                UiLang::En => "Folder Organizer → Apply File Moves".to_string(),
            },
            "write_local",
        ),
        "mcp_hub_call" => (
            match lang {
                UiLang::Ko => "외부 로컬 MCP 쓰기 툴 호출".to_string(),
                UiLang::Ja => "外部ローカルMCP書込ツール呼出".to_string(),
                UiLang::En => "External Local MCP Write Tool Call".to_string(),
            },
            "external_call",
        ),
        other => (
            redact_agent_secrets(&clean_line(other, 48)),
            "write_local",
        ),
    }
}

/// Enable or disable the Chalkboard's inline Sentinel Policy & Audit Inspector view (`SPEC-AGT-06`).
pub fn set_security_view(enabled: bool) -> AgentBoardSnapshot {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.security_view = enabled;
        if enabled {
            g.inbox_view = false;
            g.plan_view = false;
            g.budget_view = false;
        }
        g.snapshot()
    };
    notify_agent_changed(enabled);
    snap
}

/// Toggle the Chalkboard's inline Sentinel Policy & Audit Inspector view (`SPEC-AGT-06`).
pub fn toggle_security_view() -> AgentBoardSnapshot {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        if g.budget_view {
            // Return from budget sub-view back to main mission board via header back button
            g.budget_view = false;
            g.security_view = false;
        } else {
            g.security_view = !g.security_view;
            if g.security_view {
                g.inbox_view = false;
                g.plan_view = false;
                g.budget_view = false;
            }
        }
        g.snapshot()
    };
    notify_agent_changed(false);
    snap
}

/// Enable or disable the Chalkboard's Sentinel Autonomy Budget view (`SPEC-AGT-10`).
pub fn set_budget_view(enabled: bool) -> AgentBoardSnapshot {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.budget_view = enabled;
        if enabled {
            g.security_view = false;
            g.inbox_view = false;
            g.plan_view = false;
        }
        g.snapshot()
    };
    notify_agent_changed(enabled);
    snap
}

/// Toggle between the Chalkboard's Sentinel Autonomy Budget view and Policy/Audit view (`SPEC-AGT-10`).
pub fn toggle_budget_view() -> AgentBoardSnapshot {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        if g.budget_view {
            g.budget_view = false;
            g.security_view = true;
            g.inbox_view = false;
            g.plan_view = false;
        } else {
            g.budget_view = true;
            g.security_view = false;
            g.inbox_view = false;
            g.plan_view = false;
        }
        g.snapshot()
    };
    notify_agent_changed(false);
    snap
}

/// Grant a preset Sentinel Autonomy Budget lease, record audit & refresh Chalkboard (`SPEC-AGT-10`).
pub fn grant_budget_preset_and_notify(
    preset: crate::agent_budget::BudgetPreset,
    lang: UiLang,
) -> AgentBoardSnapshot {
    let b = crate::agent_budget::grant_global_budget_preset(preset, lang);
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.record_audit(
            "autonomy_budget",
            "budget_granted",
            &format!(
                "{} ({}m / {} ops)",
                preset.id(),
                b.duration_mins,
                b.max_ops
            ),
        );
        g.snapshot()
    };
    notify_agent_changed(false);
    snap
}

/// Grant a custom Sentinel Autonomy Budget lease (`SPEC-AGT-10`).
pub fn grant_budget_custom_and_notify(
    max_risk: crate::agent_budget::BudgetMaxRisk,
    duration_mins: u32,
    max_ops: u32,
    label: Option<&str>,
) -> Result<AgentBoardSnapshot, String> {
    let b = crate::agent_budget::grant_global_budget(
        max_risk,
        duration_mins,
        max_ops,
        None,
        label,
    )?;
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.record_audit(
            "autonomy_budget",
            "budget_granted",
            &format!(
                "{} ({}m / {} ops)",
                max_risk.as_str(),
                b.duration_mins,
                b.max_ops
            ),
        );
        g.snapshot()
    };
    notify_agent_changed(false);
    Ok(snap)
}

/// Immediately revoke the active Sentinel Autonomy Budget lease (`SPEC-AGT-10`).
pub fn revoke_budget_and_notify(reason: &str) -> AgentBoardSnapshot {
    let _ = crate::agent_budget::revoke_global_budget(reason);
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.record_audit(
            "autonomy_budget",
            "budget_revoked",
            if reason.trim().is_empty() {
                "Immediate user revoke (Fail-Closed)"
            } else {
                reason
            },
        );
        g.snapshot()
    };
    notify_agent_changed(false);
    snap
}

/// Enable or disable the Chalkboard's Delegation Notification Inbox view (`SPEC-AGT-08`).
pub fn set_inbox_view(enabled: bool) -> AgentBoardSnapshot {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.inbox_view = enabled;
        if enabled {
            g.security_view = false;
            g.plan_view = false;
            g.budget_view = false;
        }
        g.snapshot()
    };
    notify_agent_changed(enabled);
    snap
}

/// Toggle the Chalkboard's Delegation Notification Inbox view (`SPEC-AGT-08`).
pub fn toggle_inbox_view() -> AgentBoardSnapshot {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.inbox_view = !g.inbox_view;
        if g.inbox_view {
            g.security_view = false;
            g.plan_view = false;
            g.budget_view = false;
        }
        g.snapshot()
    };
    notify_agent_changed(false);
    snap
}

/// Toggle Unread-only filter inside the Chalkboard Delegation Inbox view (`SPEC-AGT-08`).
pub fn toggle_inbox_unread_only() -> AgentBoardSnapshot {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.inbox_unread_only = !g.inbox_unread_only;
        g.snapshot()
    };
    notify_agent_changed(false);
    snap
}

/// Enable or disable the Chalkboard's Preflight Plan Editor view (`SPEC-AGT-09`).
/// When enabling and no plan is staged yet, automatically stages `MorningPrep` so the checklist is immediately interactive.
pub fn set_plan_view(enabled: bool, lang: UiLang) -> AgentBoardSnapshot {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.plan_view = enabled;
        if enabled {
            g.security_view = false;
            g.inbox_view = false;
            g.budget_view = false;
            if g.preflight_plan.is_none() {
                g.seq += 1;
                let plan = crate::agent_plan::build_preset_preflight_plan(
                    SecretaryPreset::MorningPrep,
                    lang,
                    g.seq,
                );
                if let Some(ref dir) = g.storage_dir {
                    let _ = crate::agent_plan::save_plan_draft_to(dir, Some(&plan));
                }
                g.preflight_plan = Some(plan);
            }
        }
        g.snapshot()
    };
    notify_agent_changed(enabled);
    snap
}

/// Toggle the Chalkboard's Preflight Plan Editor view (`SPEC-AGT-09`).
pub fn toggle_plan_view(lang: UiLang) -> AgentBoardSnapshot {
    let currently = {
        let g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.plan_view
    };
    set_plan_view(!currently, lang)
}

/// Stage one of the 4 built-in Secretary presets as an interactive Preflight Plan (`SPEC-AGT-09`).
pub fn stage_preset_preflight_plan(preset: SecretaryPreset, lang: UiLang) -> AgentBoardSnapshot {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.seq += 1;
        let plan = crate::agent_plan::build_preset_preflight_plan(preset, lang, g.seq);
        let title = plan.title.clone();
        if let Some(ref dir) = g.storage_dir {
            let _ = crate::agent_plan::save_plan_draft_to(dir, Some(&plan));
        }
        g.preflight_plan = Some(plan);
        g.plan_view = true;
        g.security_view = false;
        g.inbox_view = false;
        g.budget_view = false;
        g.record_audit("plan_stage", "staged", &title);
        g.snapshot()
    };
    notify_agent_changed(true);
    snap
}

/// Stage a custom multi-step Preflight Plan (`SPEC-AGT-09`).
pub fn stage_custom_preflight_plan(
    title: &str,
    raw_steps: &[String],
    lang: UiLang,
) -> Result<AgentBoardSnapshot, String> {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.seq += 1;
        let plan =
            crate::agent_plan::build_custom_preflight_plan(title, raw_steps, lang, g.seq)?;
        let clean_title = plan.title.clone();
        if let Some(ref dir) = g.storage_dir {
            let _ = crate::agent_plan::save_plan_draft_to(dir, Some(&plan));
        }
        g.preflight_plan = Some(plan);
        g.plan_view = true;
        g.security_view = false;
        g.inbox_view = false;
        g.budget_view = false;
        g.record_audit("plan_stage_custom", "staged", &clean_title);
        g.snapshot()
    };
    notify_agent_changed(true);
    Ok(snap)
}

/// Toggle include/skip on a staged Preflight Plan step by 1-based `step_id` (`SPEC-AGT-09`).
pub fn toggle_preflight_step(step_id: usize) -> Result<(AgentBoardSnapshot, bool), String> {
    let (snap, now_enabled) = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        let plan = g
            .preflight_plan
            .as_mut()
            .ok_or_else(|| "No staged preflight plan. Stage a preset or custom plan first.".to_string())?;
        let now_enabled = crate::agent_plan::toggle_step(plan, step_id)?;
        let plan_clone = plan.clone();
        if let Some(ref dir) = g.storage_dir {
            let _ = crate::agent_plan::save_plan_draft_to(dir, Some(&plan_clone));
        }
        let note = format!("step #{step_id} -> {}", if now_enabled { "include" } else { "skip" });
        g.record_audit("plan_toggle_step", "updated", &note);
        (g.snapshot(), now_enabled)
    };
    notify_agent_changed(false);
    Ok((snap, now_enabled))
}

/// Set exact enabled state on a single staged Preflight Plan step (`SPEC-AGT-09`).
pub fn set_preflight_step_enabled(
    step_id: usize,
    enabled: bool,
) -> Result<AgentBoardSnapshot, String> {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        let plan = g
            .preflight_plan
            .as_mut()
            .ok_or_else(|| "No staged preflight plan.".to_string())?;
        crate::agent_plan::set_step_enabled(plan, step_id, enabled)?;
        let plan_clone = plan.clone();
        if let Some(ref dir) = g.storage_dir {
            let _ = crate::agent_plan::save_plan_draft_to(dir, Some(&plan_clone));
        }
        g.snapshot()
    };
    notify_agent_changed(false);
    Ok(snap)
}

/// Replace the set of enabled step IDs on the staged Preflight Plan (`SPEC-AGT-09`).
pub fn set_preflight_steps_enabled(enabled_ids: &[usize]) -> Result<AgentBoardSnapshot, String> {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        let plan = g
            .preflight_plan
            .as_mut()
            .ok_or_else(|| "No staged preflight plan.".to_string())?;
        crate::agent_plan::set_enabled_step_ids(plan, enabled_ids)?;
        let plan_clone = plan.clone();
        if let Some(ref dir) = g.storage_dir {
            let _ = crate::agent_plan::save_plan_draft_to(dir, Some(&plan_clone));
        }
        g.snapshot()
    };
    notify_agent_changed(false);
    Ok(snap)
}

/// Re-enable every step on the staged Preflight Plan (`SPEC-AGT-09`).
pub fn select_all_preflight_steps() -> Result<AgentBoardSnapshot, String> {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        let plan = g
            .preflight_plan
            .as_mut()
            .ok_or_else(|| "No staged preflight plan.".to_string())?;
        crate::agent_plan::select_all_steps(plan);
        let plan_clone = plan.clone();
        if let Some(ref dir) = g.storage_dir {
            let _ = crate::agent_plan::save_plan_draft_to(dir, Some(&plan_clone));
        }
        g.snapshot()
    };
    notify_agent_changed(false);
    Ok(snap)
}

/// Append a user custom step (secret-redacted) to the staged Preflight Plan (`SPEC-AGT-09`).
pub fn add_preflight_custom_step(
    title: &str,
    permission: StepPermission,
    lang: UiLang,
) -> Result<(AgentBoardSnapshot, crate::agent_plan::PreflightStep), String> {
    let (snap, added) = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        let plan = g
            .preflight_plan
            .as_mut()
            .ok_or_else(|| "No staged preflight plan. Stage a plan before adding steps.".to_string())?;
        let added = crate::agent_plan::add_custom_step(plan, title, permission, lang)?;
        let plan_clone = plan.clone();
        if let Some(ref dir) = g.storage_dir {
            let _ = crate::agent_plan::save_plan_draft_to(dir, Some(&plan_clone));
        }
        let added_title = added.title.clone();
        g.record_audit("plan_add_step", "added", &added_title);
        (g.snapshot(), added)
    };
    notify_agent_changed(false);
    Ok((snap, added))
}

/// Remove a user-added custom step from the staged Preflight Plan (`SPEC-AGT-09`).
pub fn remove_preflight_custom_step(step_id: usize) -> Result<AgentBoardSnapshot, String> {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        let plan = g
            .preflight_plan
            .as_mut()
            .ok_or_else(|| "No staged preflight plan.".to_string())?;
        crate::agent_plan::remove_custom_step(plan, step_id)?;
        let plan_clone = plan.clone();
        if let Some(ref dir) = g.storage_dir {
            let _ = crate::agent_plan::save_plan_draft_to(dir, Some(&plan_clone));
        }
        g.snapshot()
    };
    notify_agent_changed(false);
    Ok(snap)
}

/// Cancel and clear the staged Preflight Plan, returning to the Chalkboard work view (`SPEC-AGT-09`).
pub fn cancel_preflight_plan() -> AgentBoardSnapshot {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        let prev_title = g
            .preflight_plan
            .take()
            .map(|p| p.title)
            .unwrap_or_default();
        g.plan_view = false;
        if let Some(ref dir) = g.storage_dir {
            let _ = crate::agent_plan::save_plan_draft_to(dir, None);
        }
        if !prev_title.is_empty() {
            g.record_audit("plan_cancel", "cancelled", &prev_title);
        }
        g.snapshot()
    };
    notify_agent_changed(false);
    snap
}

/// Return structured JSON status of the current Preflight Plan (`SPEC-AGT-09`).
pub fn current_preflight_plan_json(lang: UiLang) -> Value {
    let g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
    crate::agent_plan::plan_status_json(g.preflight_plan.as_ref(), g.plan_view, lang)
}

fn skipped_preflight_note(lang: UiLang) -> String {
    match lang {
        UiLang::Ko => "프리플라이트에서 건너뜀".to_string(),
        UiLang::Ja => "プリフライトでスキップ".to_string(),
        UiLang::En => "Skipped in Preflight".to_string(),
    }
}

/// Execute ONLY the enabled steps of the currently staged Preflight Plan (`SPEC-AGT-09`).
/// Disabled steps are genuinely skipped and recorded as `StepStatus::Skipped` in the resulting
/// mission, Mission History (`SPEC-AGT-05`), and Delegation Inbox (`SPEC-AGT-08`).
pub fn execute_staged_preflight_plan(
    config_dir: &Path,
    clipboard_text: Option<&str>,
    knowledge_folders: &[String],
    lang: UiLang,
) -> Result<AgentBoardSnapshot, String> {
    let plan = {
        let g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.preflight_plan
            .clone()
            .ok_or_else(|| "No staged preflight plan to execute.".to_string())?
    };
    if plan.enabled_count() == 0 {
        return Err("At least one step must be enabled before running the plan.".to_string());
    }

    let now = now_stamp();
    let skip_note = skipped_preflight_note(lang);
    let skipped_cnt = plan.skipped_count();
    let enabled_cnt = plan.enabled_count();
    let total_cnt = plan.total_count();

    let (mut steps, mut summary_lines, mut mission_status, mut pending, mut deferred, preset_id) =
        match plan.preset {
            Some(SecretaryPreset::MorningPrep) => {
                let run_s1 = plan.is_template_step_enabled(1);
                let run_s2 = plan.is_template_step_enabled(2);
                let run_s3 = plan.is_template_step_enabled(3);
                let run_s4 = plan.is_template_step_enabled(4);

                let (event_cnt, memo_cnt, focus_min, mut diary_tasks) = if run_s1 || run_s3 || run_s4 {
                    let briefing = morning_briefing::collect_morning_briefing(config_dir, lang);
                    let mut tasks = Vec::new();
                    for ev in briefing.today_events.iter().take(3) {
                        tasks.push(format!("[{}] {}", ev.time_label, ev.summary));
                    }
                    for memo in briefing.open_memos.iter().take(2) {
                        tasks.push(memo.text.clone());
                    }
                    (
                        briefing.today_events.len(),
                        briefing.open_memos.len(),
                        briefing.focus.today_focus_mins,
                        tasks,
                    )
                } else {
                    (0, 0, 0, Vec::new())
                };
                if diary_tasks.is_empty() && (run_s3 || run_s4) {
                    diary_tasks.push(match lang {
                        UiLang::Ko => "오늘 핵심 목표 1가지 정하기".to_string(),
                        UiLang::Ja => "今日の最優先タスクを1つ決める".to_string(),
                        UiLang::En => "Pick today's #1 priority task".to_string(),
                    });
                }
                let wellness = if run_s2 {
                    Some(wellness_guard::get_wellness_summary(config_dir, true, 20))
                } else {
                    None
                };

                let mut budget_auto_note: Option<String> = None;
                let auto_allow = {
                    let g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
                    g.always_allowed.contains("diary_sync")
                } || {
                    if let crate::agent_budget::BudgetEvalDecision::AutoApproved {
                        remaining_ops,
                        max_ops,
                        ..
                    } = crate::agent_budget::try_consume_global_budget(
                        "diary_sync",
                        StepPermission::WriteLocal,
                        ApprovalRiskLevel::Medium,
                        "task_diary",
                        &plan.title,
                    ) {
                        budget_auto_note = Some(format!(
                            "Auto-approved (Budget {remaining_ops}/{max_ops} left)"
                        ));
                        let _ = crate::agent_inbox::push_global_inbox_item(
                            crate::agent_inbox::InboxSource::Mission,
                            crate::agent_inbox::InboxSeverity::Completed,
                            &plan.title,
                            &format!("Autonomy Budget auto-approved diary_sync ({remaining_ops}/{max_ops} left)"),
                            "/budget",
                        );
                        true
                    } else {
                        false
                    }
                };
                if let Some(ref bnote) = budget_auto_note {
                    let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
                    g.record_audit("diary_sync", "budget_auto", bnote);
                }

                let mut steps = Vec::with_capacity(plan.steps.len());
                let mut m_status = MissionStatus::Completed;
                let mut pend: Option<PendingApproval> = None;
                let mut def: Option<DeferredWriteOp> = None;

                for ps in &plan.steps {
                    if !ps.enabled {
                        steps.push(MissionStep {
                            id: ps.id,
                            title: ps.title.clone(),
                            detail: ps.detail.clone(),
                            permission: ps.permission,
                            status: StepStatus::Skipped,
                            result: skip_note.clone(),
                        });
                        continue;
                    }
                    match ps.template_step_id {
                        Some(1) => steps.push(MissionStep {
                            id: ps.id,
                            title: ps.title.clone(),
                            detail: ps.detail.clone(),
                            permission: StepPermission::ReadOnly,
                            status: StepStatus::Done,
                            result: format!("{event_cnt} events / {memo_cnt} memos / {focus_min}m"),
                        }),
                        Some(2) => {
                            let w = wellness.as_ref();
                            steps.push(MissionStep {
                                id: ps.id,
                                title: ps.title.clone(),
                                detail: ps.detail.clone(),
                                permission: StepPermission::ReadOnly,
                                status: StepStatus::Done,
                                result: format!(
                                    "today {} / streak {}d",
                                    w.map(|x| x.today_total).unwrap_or(0),
                                    w.map(|x| x.streak_days).unwrap_or(0)
                                ),
                            });
                        }
                        Some(3) => steps.push(MissionStep {
                            id: ps.id,
                            title: ps.title.clone(),
                            detail: ps.detail.clone(),
                            permission: StepPermission::ReadOnly,
                            status: StepStatus::Done,
                            result: format!("{} items ready", diary_tasks.len()),
                        }),
                        Some(4) => {
                            if auto_allow {
                                let _ = task_diary::plan_diary_tasks(&plan.title, &diary_tasks);
                                steps.push(MissionStep {
                                    id: ps.id,
                                    title: ps.title.clone(),
                                    detail: ps.detail.clone(),
                                    permission: StepPermission::WriteLocal,
                                    status: StepStatus::Done,
                                    result: format!("Saved {} tasks", diary_tasks.len()),
                                });
                            } else {
                                m_status = MissionStatus::WaitingApproval;
                                let diff_lines: Vec<ApprovalDiffLine> = diary_tasks
                                    .iter()
                                    .take(3)
                                    .map(|t| {
                                        ApprovalDiffLine::new(
                                            ApprovalDiffKind::Add,
                                            &format!("[Task Diary] {t}"),
                                        )
                                    })
                                    .collect();
                                pend = Some(PendingApproval {
                                    step_id: ps.id,
                                    action_key: "diary_sync".to_string(),
                                    title: ps.title.clone(),
                                    summary: match lang {
                                        UiLang::Ko => format!(
                                            "선택된 프리플라이트 결과 {}건을 작업 일기에 저장할까요?",
                                            diary_tasks.len()
                                        ),
                                        UiLang::Ja => format!(
                                            "選択プリフライト結果 {}件を作業日記へ保存しますか？",
                                            diary_tasks.len()
                                        ),
                                        UiLang::En => format!(
                                            "Save {} prioritized items from Preflight to Task Diary?",
                                            diary_tasks.len()
                                        ),
                                    },
                                    permission: StepPermission::WriteLocal,
                                    payload_preview: diary_tasks.join(" / "),
                                    preview_lines: diff_lines,
                                    reversible: true,
                                    target_scope: "task_diary".to_string(),
                                });
                                def = Some(DeferredWriteOp::CommitDiary {
                                    title: plan.title.clone(),
                                    tasks: diary_tasks.clone(),
                                });
                                steps.push(MissionStep {
                                    id: ps.id,
                                    title: ps.title.clone(),
                                    detail: ps.detail.clone(),
                                    permission: StepPermission::WriteLocal,
                                    status: StepStatus::WaitingApproval,
                                    result: String::new(),
                                });
                            }
                        }
                        _ => steps.push(MissionStep {
                            id: ps.id,
                            title: ps.title.clone(),
                            detail: ps.detail.clone(),
                            permission: ps.permission,
                            status: StepStatus::Done,
                            result: "OK".to_string(),
                        }),
                    }
                }

                let sums = vec![match lang {
                    UiLang::Ko => format!(
                        "프리플라이트 실행: {enabled_cnt}/{total_cnt}단계 포함 · {skipped_cnt}단계 건너뜀"
                    ),
                    UiLang::Ja => format!(
                        "プリフライト実行: {enabled_cnt}/{total_cnt}段階実施・{skipped_cnt}段階スキップ"
                    ),
                    UiLang::En => format!(
                        "Preflight executed: {enabled_cnt}/{total_cnt} enabled · {skipped_cnt} skipped"
                    ),
                }];
                (
                    steps,
                    sums,
                    m_status,
                    pend,
                    def,
                    Some(SecretaryPreset::MorningPrep.id().to_string()),
                )
            }
            Some(SecretaryPreset::ClipboardTriage) => {
                let raw_clip = clipboard_text.unwrap_or("").trim();
                let redacted = redact_agent_secrets(raw_clip);
                let parsed = if redacted.is_empty() {
                    Err("empty".to_string())
                } else {
                    quick_capture::parse_brain_dump(&redacted, Some(&plan.title), CaptureTarget::Auto)
                };
                let mut budget_auto_note: Option<String> = None;
                let auto_allow = {
                    let g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
                    g.always_allowed.contains("quick_capture")
                } || {
                    if parsed.is_ok() {
                        if let crate::agent_budget::BudgetEvalDecision::AutoApproved {
                            remaining_ops,
                            max_ops,
                            ..
                        } = crate::agent_budget::try_consume_global_budget(
                            "quick_capture",
                            StepPermission::WriteLocal,
                            ApprovalRiskLevel::Medium,
                            "diary_and_memos",
                            &plan.title,
                        ) {
                            budget_auto_note = Some(format!(
                                "Auto-approved (Budget {remaining_ops}/{max_ops} left)"
                            ));
                            let _ = crate::agent_inbox::push_global_inbox_item(
                                crate::agent_inbox::InboxSource::Mission,
                                crate::agent_inbox::InboxSeverity::Completed,
                                &plan.title,
                                &format!("Autonomy Budget auto-approved quick_capture ({remaining_ops}/{max_ops} left)"),
                                "/budget",
                            );
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if let Some(ref bnote) = budget_auto_note {
                    let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
                    g.record_audit("quick_capture", "budget_auto", bnote);
                }
                let mut steps = Vec::with_capacity(plan.steps.len());
                let mut m_status = MissionStatus::Completed;
                let mut pend: Option<PendingApproval> = None;
                let mut def: Option<DeferredWriteOp> = None;
                for ps in &plan.steps {
                    if !ps.enabled {
                        steps.push(MissionStep {
                            id: ps.id,
                            title: ps.title.clone(),
                            detail: ps.detail.clone(),
                            permission: ps.permission,
                            status: StepStatus::Skipped,
                            result: skip_note.clone(),
                        });
                        continue;
                    }
                    match ps.template_step_id {
                        Some(1) => steps.push(MissionStep {
                            id: ps.id,
                            title: ps.title.clone(),
                            detail: ps.detail.clone(),
                            permission: StepPermission::ReadOnly,
                            status: StepStatus::Done,
                            result: format!("{} chars inspected", redacted.chars().count()),
                        }),
                        Some(2) => {
                            let res = match &parsed {
                                Ok(p) => format!("{} tasks / {} memos", p.diary_tasks.len(), p.memo_items.len()),
                                Err(_) => "0 items (clipboard empty)".to_string(),
                            };
                            steps.push(MissionStep {
                                id: ps.id,
                                title: ps.title.clone(),
                                detail: ps.detail.clone(),
                                permission: StepPermission::ReadOnly,
                                status: StepStatus::Done,
                                result: res,
                            });
                        }
                        Some(3) => match &parsed {
                            Ok(p) if auto_allow => {
                                let _ = quick_capture::execute_quick_capture(p, config_dir, false);
                                steps.push(MissionStep {
                                    id: ps.id,
                                    title: ps.title.clone(),
                                    detail: ps.detail.clone(),
                                    permission: StepPermission::WriteLocal,
                                    status: StepStatus::Done,
                                    result: format!(
                                        "Committed {} tasks / {} memos",
                                        p.diary_tasks.len(),
                                        p.memo_items.len()
                                    ),
                                });
                            }
                            Ok(p) => {
                                m_status = MissionStatus::WaitingApproval;
                                pend = Some(PendingApproval {
                                    step_id: ps.id,
                                    action_key: "quick_capture".to_string(),
                                    title: ps.title.clone(),
                                    summary: match lang {
                                        UiLang::Ko => format!(
                                            "추출된 할 일 {}건·메모 {}건을 저장할까요?",
                                            p.diary_tasks.len(),
                                            p.memo_items.len()
                                        ),
                                        UiLang::Ja => format!(
                                            "抽出したタスク{}件・メモ{}件を保存しますか？",
                                            p.diary_tasks.len(),
                                            p.memo_items.len()
                                        ),
                                        UiLang::En => format!(
                                            "Commit {} tasks and {} memos locally?",
                                            p.diary_tasks.len(),
                                            p.memo_items.len()
                                        ),
                                    },
                                    permission: StepPermission::WriteLocal,
                                    payload_preview: clean_line(&redacted, 100),
                                    preview_lines: vec![ApprovalDiffLine::new(
                                        ApprovalDiffKind::Add,
                                        &format!(
                                            "{} tasks + {} memos",
                                            p.diary_tasks.len(),
                                            p.memo_items.len()
                                        ),
                                    )],
                                    reversible: false,
                                    target_scope: "diary_and_memos".to_string(),
                                });
                                def = Some(DeferredWriteOp::CommitQuickCapture {
                                    raw_text: redacted.clone(),
                                    title: plan.title.clone(),
                                });
                                steps.push(MissionStep {
                                    id: ps.id,
                                    title: ps.title.clone(),
                                    detail: ps.detail.clone(),
                                    permission: StepPermission::WriteLocal,
                                    status: StepStatus::WaitingApproval,
                                    result: String::new(),
                                });
                            }
                            Err(_) => steps.push(MissionStep {
                                id: ps.id,
                                title: ps.title.clone(),
                                detail: ps.detail.clone(),
                                permission: StepPermission::WriteLocal,
                                status: StepStatus::Done,
                                result: "No clipboard items to write".to_string(),
                            }),
                        },
                        _ => steps.push(MissionStep {
                            id: ps.id,
                            title: ps.title.clone(),
                            detail: ps.detail.clone(),
                            permission: ps.permission,
                            status: StepStatus::Done,
                            result: "OK".to_string(),
                        }),
                    }
                }
                let sums = vec![match lang {
                    UiLang::Ko => format!(
                        "클립 정리 프리플라이트: {enabled_cnt}/{total_cnt}단계 실행 · {skipped_cnt}단계 건너뜀"
                    ),
                    UiLang::Ja => format!(
                        "クリップ整理プリフライト: {enabled_cnt}/{total_cnt}実行・{skipped_cnt}スキップ"
                    ),
                    UiLang::En => format!(
                        "Clipboard Triage Preflight: {enabled_cnt}/{total_cnt} run · {skipped_cnt} skipped"
                    ),
                }];
                (
                    steps,
                    sums,
                    m_status,
                    pend,
                    def,
                    Some(SecretaryPreset::ClipboardTriage.id().to_string()),
                )
            }
            Some(SecretaryPreset::KnowledgeAudit) => {
                let folder_cnt = knowledge_folders.len();
                let (doc_cnt, chunk_cnt) = if plan.is_template_step_enabled(2) && !knowledge_folders.is_empty() {
                    let idx = local_rag::get_or_refresh_knowledge_index(knowledge_folders, false);
                    (idx.stats.file_count, idx.stats.chunk_count)
                } else {
                    (0, 0)
                };
                let mut steps = Vec::with_capacity(plan.steps.len());
                for ps in &plan.steps {
                    if !ps.enabled {
                        steps.push(MissionStep {
                            id: ps.id,
                            title: ps.title.clone(),
                            detail: ps.detail.clone(),
                            permission: ps.permission,
                            status: StepStatus::Skipped,
                            result: skip_note.clone(),
                        });
                        continue;
                    }
                    let res = match ps.template_step_id {
                        Some(1) => format!("{folder_cnt} folders"),
                        Some(2) => format!("{doc_cnt} docs / {chunk_cnt} chunks"),
                        Some(3) => "OK (0 writes)".to_string(),
                        _ => "OK".to_string(),
                    };
                    steps.push(MissionStep {
                        id: ps.id,
                        title: ps.title.clone(),
                        detail: ps.detail.clone(),
                        permission: ps.permission,
                        status: StepStatus::Done,
                        result: res,
                    });
                }
                let sums = vec![match lang {
                    UiLang::Ko => format!(
                        "지식 점검 프리플라이트 완료 ({enabled_cnt}/{total_cnt} 실행 · {skipped_cnt} 건너뜀)"
                    ),
                    UiLang::Ja => format!(
                        "ノート点検プリフライト完了（{enabled_cnt}/{total_cnt} 実行・{skipped_cnt} スキップ）"
                    ),
                    UiLang::En => format!(
                        "Knowledge Audit Preflight done ({enabled_cnt}/{total_cnt} run · {skipped_cnt} skipped)"
                    ),
                }];
                (
                    steps,
                    sums,
                    MissionStatus::Completed,
                    None,
                    None,
                    Some(SecretaryPreset::KnowledgeAudit.id().to_string()),
                )
            }
            Some(SecretaryPreset::DailyWrapup) => {
                let focus = focus_stats::current_focus_summary();
                let wellness = wellness_guard::get_wellness_summary(config_dir, true, 20);
                let diary = task_diary::current_diary();
                let done_tasks = diary.completed_count();
                let total_tasks = diary.tasks.len();
                let wrapup_md = format!(
                    "# Daily Wrap-up ({})\n\n- Focus: {}m ({} sessions, {}d streak)\n- 20-20-20 Wellness: {} completed\n- Task Diary: {}/{} completed\n",
                    wellness.today_date,
                    focus.today_focus_mins,
                    focus.today_sessions,
                    focus.current_streak_days,
                    wellness.today_total,
                    done_tasks,
                    total_tasks
                );
                let mut budget_auto_note: Option<String> = None;
                let auto_allow = {
                    let g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
                    g.always_allowed.contains("wrapup_export")
                } || {
                    if let crate::agent_budget::BudgetEvalDecision::AutoApproved {
                        remaining_ops,
                        max_ops,
                        ..
                    } = crate::agent_budget::try_consume_global_budget(
                        "wrapup_export",
                        StepPermission::WriteLocal,
                        ApprovalRiskLevel::Low,
                        "clipboard",
                        &plan.title,
                    ) {
                        budget_auto_note = Some(format!(
                            "Auto-approved (Budget {remaining_ops}/{max_ops} left)"
                        ));
                        let _ = crate::agent_inbox::push_global_inbox_item(
                            crate::agent_inbox::InboxSource::Mission,
                            crate::agent_inbox::InboxSeverity::Completed,
                            &plan.title,
                            &format!("Autonomy Budget auto-approved wrapup_export ({remaining_ops}/{max_ops} left)"),
                            "/budget",
                        );
                        true
                    } else {
                        false
                    }
                };
                if let Some(ref bnote) = budget_auto_note {
                    let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
                    g.record_audit("wrapup_export", "budget_auto", bnote);
                }
                let mut steps = Vec::with_capacity(plan.steps.len());
                let mut m_status = MissionStatus::Completed;
                let mut pend: Option<PendingApproval> = None;
                let mut def: Option<DeferredWriteOp> = None;
                for ps in &plan.steps {
                    if !ps.enabled {
                        steps.push(MissionStep {
                            id: ps.id,
                            title: ps.title.clone(),
                            detail: ps.detail.clone(),
                            permission: ps.permission,
                            status: StepStatus::Skipped,
                            result: skip_note.clone(),
                        });
                        continue;
                    }
                    match ps.template_step_id {
                        Some(1) => steps.push(MissionStep {
                            id: ps.id,
                            title: ps.title.clone(),
                            detail: ps.detail.clone(),
                            permission: StepPermission::ReadOnly,
                            status: StepStatus::Done,
                            result: format!("{}m ({}d streak)", focus.today_focus_mins, focus.current_streak_days),
                        }),
                        Some(2) => steps.push(MissionStep {
                            id: ps.id,
                            title: ps.title.clone(),
                            detail: ps.detail.clone(),
                            permission: StepPermission::ReadOnly,
                            status: StepStatus::Done,
                            result: format!("{} done", wellness.today_total),
                        }),
                        Some(3) => steps.push(MissionStep {
                            id: ps.id,
                            title: ps.title.clone(),
                            detail: ps.detail.clone(),
                            permission: StepPermission::ReadOnly,
                            status: StepStatus::Done,
                            result: format!("{done_tasks}/{total_tasks} tasks"),
                        }),
                        Some(4) => {
                            if auto_allow {
                                steps.push(MissionStep {
                                    id: ps.id,
                                    title: ps.title.clone(),
                                    detail: ps.detail.clone(),
                                    permission: StepPermission::WriteLocal,
                                    status: StepStatus::Done,
                                    result: "Ready for clipboard".to_string(),
                                });
                            } else {
                                m_status = MissionStatus::WaitingApproval;
                                pend = Some(PendingApproval {
                                    step_id: ps.id,
                                    action_key: "wrapup_export".to_string(),
                                    title: ps.title.clone(),
                                    summary: match lang {
                                        UiLang::Ko => "하루 마감 Markdown 리포트를 생성해 내보낼까요?".to_string(),
                                        UiLang::Ja => "1日の締めMarkdownレポートを出力しますか？".to_string(),
                                        UiLang::En => "Export Daily Wrap-up Markdown report?".to_string(),
                                    },
                                    permission: StepPermission::WriteLocal,
                                    payload_preview: format!("Focus {}m · Tasks {done_tasks}/{total_tasks}", focus.today_focus_mins),
                                    preview_lines: vec![ApprovalDiffLine::new(
                                        ApprovalDiffKind::Add,
                                        &format!("[Clipboard] Daily Wrap-up ({}m focus)", focus.today_focus_mins),
                                    )],
                                    reversible: true,
                                    target_scope: "clipboard".to_string(),
                                });
                                def = Some(DeferredWriteOp::ExportWrapupMarkdown {
                                    markdown: wrapup_md.clone(),
                                });
                                steps.push(MissionStep {
                                    id: ps.id,
                                    title: ps.title.clone(),
                                    detail: ps.detail.clone(),
                                    permission: StepPermission::WriteLocal,
                                    status: StepStatus::WaitingApproval,
                                    result: String::new(),
                                });
                            }
                        }
                        _ => steps.push(MissionStep {
                            id: ps.id,
                            title: ps.title.clone(),
                            detail: ps.detail.clone(),
                            permission: ps.permission,
                            status: StepStatus::Done,
                            result: "OK".to_string(),
                        }),
                    }
                }
                let sums = vec![match lang {
                    UiLang::Ko => format!(
                        "하루 마감 프리플라이트: {enabled_cnt}/{total_cnt}단계 실행 · {skipped_cnt}단계 건너뜀"
                    ),
                    UiLang::Ja => format!(
                        "1日締めプリフライト: {enabled_cnt}/{total_cnt}実行・{skipped_cnt}スキップ"
                    ),
                    UiLang::En => format!(
                        "Daily Wrap-up Preflight: {enabled_cnt}/{total_cnt} run · {skipped_cnt} skipped"
                    ),
                }];
                (
                    steps,
                    sums,
                    m_status,
                    pend,
                    def,
                    Some(SecretaryPreset::DailyWrapup.id().to_string()),
                )
            }
            None => {
                // Custom multi-step Preflight Plan
                let mut steps = Vec::with_capacity(plan.steps.len());
                let mut m_status = MissionStatus::Completed;
                let mut pend: Option<PendingApproval> = None;
                let mut def: Option<DeferredWriteOp> = None;
                let always = {
                    let g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
                    g.always_allowed.clone()
                };
                for ps in &plan.steps {
                    if !ps.enabled {
                        steps.push(MissionStep {
                            id: ps.id,
                            title: ps.title.clone(),
                            detail: ps.detail.clone(),
                            permission: ps.permission,
                            status: StepStatus::Skipped,
                            result: skip_note.clone(),
                        });
                        continue;
                    }
                    let act_key = if ps.permission == StepPermission::ExternalCall {
                        "custom_plan_external"
                    } else {
                        "custom_plan_write"
                    };
                    let budget_ok = if ps.permission.requires_approval()
                        && !always.contains(act_key)
                        && pend.is_none()
                    {
                        matches!(
                            crate::agent_budget::try_consume_global_budget(
                                act_key,
                                ps.permission,
                                ps.risk_level,
                                if ps.permission == StepPermission::ExternalCall {
                                    "external"
                                } else {
                                    "local"
                                },
                                &ps.title,
                            ),
                            crate::agent_budget::BudgetEvalDecision::AutoApproved { .. }
                        )
                    } else {
                        false
                    };
                    if ps.permission.requires_approval()
                        && !always.contains(act_key)
                        && !budget_ok
                        && pend.is_none()
                    {
                        m_status = MissionStatus::WaitingApproval;
                        pend = Some(PendingApproval {
                            step_id: ps.id,
                            action_key: act_key.to_string(),
                            title: ps.title.clone(),
                            summary: match lang {
                                UiLang::Ko => format!("커스텀 플랜 단계 '{}' 실행을 승인할까요?", ps.title),
                                UiLang::Ja => format!("カスタム計画「{}」の実行を承認しますか？", ps.title),
                                UiLang::En => format!("Approve custom plan step '{}'?", ps.title),
                            },
                            permission: ps.permission,
                            payload_preview: ps.title.clone(),
                            preview_lines: vec![ApprovalDiffLine::new(
                                if ps.permission == StepPermission::ExternalCall {
                                    ApprovalDiffKind::External
                                } else {
                                    ApprovalDiffKind::Modify
                                },
                                &ps.title,
                            )],
                            reversible: ps.permission != StepPermission::ExternalCall,
                            target_scope: if ps.permission == StepPermission::ExternalCall {
                                "external".to_string()
                            } else {
                                "local".to_string()
                            },
                        });
                        def = Some(DeferredWriteOp::GenericAck {
                            ok_note: "Approved custom preflight step".to_string(),
                        });
                        steps.push(MissionStep {
                            id: ps.id,
                            title: ps.title.clone(),
                            detail: ps.detail.clone(),
                            permission: ps.permission,
                            status: StepStatus::WaitingApproval,
                            result: String::new(),
                        });
                    } else {
                        steps.push(MissionStep {
                            id: ps.id,
                            title: ps.title.clone(),
                            detail: ps.detail.clone(),
                            permission: ps.permission,
                            status: if pend.is_some() {
                                StepStatus::Pending
                            } else {
                                StepStatus::Done
                            },
                            result: if pend.is_some() {
                                String::new()
                            } else {
                                "OK".to_string()
                            },
                        });
                    }
                }
                let sums = vec![match lang {
                    UiLang::Ko => format!(
                        "커스텀 프리플라이트 실행: {enabled_cnt}/{total_cnt}단계 포함 · {skipped_cnt}단계 건너뜀"
                    ),
                    UiLang::Ja => format!(
                        "カスタム計画実行: {enabled_cnt}/{total_cnt}段階含む・{skipped_cnt}段階スキップ"
                    ),
                    UiLang::En => format!(
                        "Custom Preflight executed: {enabled_cnt}/{total_cnt} included · {skipped_cnt} skipped"
                    ),
                }];
                (steps, sums, m_status, pend, def, None)
            }
        };

    // If a preset plan ALSO had an enabled custom WriteLocal/ExternalCall step and no approval yet, gate it!
    if pending.is_none() {
        let always = {
            let g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
            g.always_allowed.clone()
        };
        for ps in plan.custom_steps().filter(|s| s.enabled && s.permission.requires_approval()) {
            let act_key = if ps.permission == StepPermission::ExternalCall {
                "custom_plan_external"
            } else {
                "custom_plan_write"
            };
            if !always.contains(act_key) {
                if let Some(st) = steps.iter_mut().find(|s| s.id == ps.id) {
                    st.status = StepStatus::WaitingApproval;
                    st.result.clear();
                }
                mission_status = MissionStatus::WaitingApproval;
                pending = Some(PendingApproval {
                    step_id: ps.id,
                    action_key: act_key.to_string(),
                    title: ps.title.clone(),
                    summary: match lang {
                        UiLang::Ko => format!("추가 단계 '{}' 실행을 승인할까요?", ps.title),
                        UiLang::Ja => format!("追加ステップ「{}」を承認しますか？", ps.title),
                        UiLang::En => format!("Approve added step '{}'?", ps.title),
                    },
                    permission: ps.permission,
                    payload_preview: ps.title.clone(),
                    preview_lines: vec![ApprovalDiffLine::new(
                        if ps.permission == StepPermission::ExternalCall {
                            ApprovalDiffKind::External
                        } else {
                            ApprovalDiffKind::Modify
                        },
                        &ps.title,
                    )],
                    reversible: ps.permission != StepPermission::ExternalCall,
                    target_scope: "local".to_string(),
                });
                deferred = Some(DeferredWriteOp::GenericAck {
                    ok_note: "Approved added preflight step".to_string(),
                });
                break;
            }
        }
    }

    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.seq += 1;
        let seq = g.seq;
        g.preflight_plan = None;
        g.plan_view = false;
        if let Some(ref dir) = g.storage_dir {
            let _ = crate::agent_plan::save_plan_draft_to(dir, None);
        }
        g.set_new_mission(AgentMission {
            id: format!("preflight-run-{seq}"),
            preset_id,
            title: plan.title.clone(),
            status: mission_status,
            started_at: now.clone(),
            updated_at: now,
            steps,
            pending_approval: pending,
            summary_lines: std::mem::take(&mut summary_lines),
        });
        g.deferred_op = deferred;
        g.record_audit(
            "plan_execute",
            if mission_status == MissionStatus::WaitingApproval {
                "waiting_approval"
            } else {
                "completed"
            },
            &format!("{} ({enabled_cnt}/{total_cnt}, skipped {skipped_cnt})", plan.title),
        );
        let inbox_sev = if mission_status == MissionStatus::WaitingApproval {
            crate::agent_inbox::InboxSeverity::PendingApproval
        } else {
            crate::agent_inbox::InboxSeverity::Completed
        };
        let inbox_summary = match lang {
            UiLang::Ko => format!("프리플라이트 {enabled_cnt}/{total_cnt}단계 실행 (건너뜀 {skipped_cnt}단계)"),
            UiLang::Ja => format!("プリフライト {enabled_cnt}/{total_cnt}実行（スキップ {skipped_cnt}）"),
            UiLang::En => format!("Preflight ran {enabled_cnt}/{total_cnt} steps ({skipped_cnt} skipped)"),
        };
        let _ = crate::agent_inbox::push_global_inbox_item(
            crate::agent_inbox::InboxSource::Mission,
            inbox_sev,
            &plan.title,
            &inbox_summary,
            if mission_status == MissionStatus::WaitingApproval {
                "/do risk"
            } else {
                "/plan"
            },
        );
        g.snapshot()
    };
    notify_agent_changed(true);
    Ok(snap)
}

/// Revoke a single Sentinel Always-Allow rule by `action_key` (`SPEC-AGT-06`).
/// Returns `Ok((snapshot, removed))` or `Err` if `action_key` is empty.
pub fn revoke_policy_rule(action_key: &str) -> Result<(AgentBoardSnapshot, bool), String> {
    let key = action_key.trim();
    if key.is_empty() {
        return Err("Missing 'action_key' to revoke.".to_string());
    }
    let (snap, removed) = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        let removed = g.always_allowed.remove(key);
        if removed {
            g.save_policy();
            g.record_audit("policy_revoke", "revoked", key);
        }
        (g.snapshot(), removed)
    };
    if removed {
        notify_agent_changed(false);
    }
    Ok((snap, removed))
}

/// Clear all persisted Sentinel audit log entries (`SPEC-AGT-06`).
pub fn clear_audit_log() -> AgentBoardSnapshot {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.audit.clear();
        if let Some(ref dir) = g.storage_dir {
            let _ = save_audit_log_to(dir, &g.audit);
        }
        g.snapshot()
    };
    notify_agent_changed(false);
    snap
}

/// Structured JSON overview of Sentinel Always-Allow policies and secret-masked audit log (`SPEC-AGT-06`).
pub fn security_status_json(limit: usize, decision_filter: Option<&str>, lang: UiLang) -> Value {
    let g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
    let lim = limit.clamp(1, MAX_AUDIT_ENTRIES);
    let filt_norm = decision_filter
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != "all");

    let policies: Vec<Value> = g
        .always_allowed
        .iter()
        .map(|k| {
            let (label, risk) = describe_policy_action_key(k, lang);
            json!({
                "action_key": k,
                "label": label,
                "risk": risk,
            })
        })
        .collect();

    let mut redacted_count = 0usize;
    let mut entries: Vec<Value> = Vec::new();
    for a in &g.audit {
        let has_redacted =
            a.detail.contains("[REDACTED") || a.mission_title.contains("[REDACTED");
        if has_redacted {
            redacted_count += 1;
        }
        if let Some(ref flt) = filt_norm {
            if !a.decision.to_ascii_lowercase().contains(flt) {
                continue;
            }
        }
        if entries.len() < lim {
            entries.push(json!({
                "timestamp": a.timestamp,
                "mission_title": redact_agent_secrets(&a.mission_title),
                "action_key": a.action_key,
                "decision": a.decision,
                "detail": redact_agent_secrets(&a.detail),
                "secret_redacted": has_redacted,
            }));
        }
    }

    json!({
        "ok": true,
        "security_view": g.security_view,
        "policy_count": policies.len(),
        "always_allowed": policies,
        "audit_total": g.audit.len(),
        "redacted_count": redacted_count,
        "filter": filt_norm,
        "entries": entries,
    })
}

/// Export a GFM Markdown Sentinel Security Policy & Audit Log report (100% secret-redacted).
pub fn export_security_audit_markdown_from_snapshot(
    snap: &AgentBoardSnapshot,
    lang: UiLang,
) -> String {
    let mut out = String::new();
    match lang {
        UiLang::Ko => {
            out.push_str("# NanikaAi Sentinel 보안 정책 & 감사 로그 리포트\n\n");
            out.push_str(&format!(
                "- 활성 상시허가 규칙: **{}건**\n- 누적 감사 기록: **{}건** (시크릿 자동 마스킹 **{}건**)\n\n",
                snap.always_allowed.len(),
                snap.audit_total.max(snap.recent_audit.len()),
                snap.redacted_audit_count
            ));
            out.push_str("## 활성 상시허가 정책 (`agent_policy.json`)\n");
        }
        UiLang::Ja => {
            out.push_str("# NanikaAi Sentinel セキュリティ方針＆監査ログレポート\n\n");
            out.push_str(&format!(
                "- 有効な常時許可ルール: **{}件**\n- 累積監査ログ: **{}件**（シークレット自動マスク **{}件**）\n\n",
                snap.always_allowed.len(),
                snap.audit_total.max(snap.recent_audit.len()),
                snap.redacted_audit_count
            ));
            out.push_str("## 有効な常時許可ポリシー (`agent_policy.json`)\n");
        }
        UiLang::En => {
            out.push_str("# NanikaAi Sentinel Security Policy & Audit Report\n\n");
            out.push_str(&format!(
                "- Active Always-Allow Rules: **{}**\n- Total Audit Entries: **{}** (Secret-Masked: **{}**)\n\n",
                snap.always_allowed.len(),
                snap.audit_total.max(snap.recent_audit.len()),
                snap.redacted_audit_count
            ));
            out.push_str("## Active Always-Allow Policies (`agent_policy.json`)\n");
        }
    }
    if snap.always_allowed.is_empty() {
        out.push_str(match lang {
            UiLang::Ko => "- (없음 — 모든 로컬 쓰기·외부 작업에 1클릭 승인 게이트 적용 중)\n\n",
            UiLang::Ja => "- （なし — すべての書込・外部操作に1クリック承認ゲート適用中）\n\n",
            UiLang::En => "- (None — 1-click Sentinel approval required for all write/external actions)\n\n",
        });
    } else {
        for key in &snap.always_allowed {
            let (desc, risk) = describe_policy_action_key(key, lang);
            out.push_str(&format!("- `{key}` ({risk}): {desc}\n"));
        }
        out.push('\n');
    }
    out.push_str(match lang {
        UiLang::Ko => "## 최근 시크릿 마스킹 감사 로그 (`agent_audit.json`)\n",
        UiLang::Ja => "## 最近のシークレットマスク監査ログ (`agent_audit.json`)\n",
        UiLang::En => "## Recent Secret-Masked Audit Log (`agent_audit.json`)\n",
    });
    if snap.recent_audit.is_empty() {
        out.push_str("- (empty)\n");
    } else {
        for a in &snap.recent_audit {
            out.push_str(&format!(
                "- `{}` [{}] `{}` — {}\n",
                a.timestamp, a.decision, a.action_key, a.detail
            ));
        }
    }
    redact_agent_secrets(&out)
}

pub fn export_security_audit_markdown(lang: UiLang) -> String {
    let snap = current_agent_snapshot();
    export_security_audit_markdown_from_snapshot(&snap, lang)
}

/// Build a zero-scroll compact Sentinel Policy & Audit Hub balloon script (`SPEC-AGT-06`).
/// Note: NEVER inserts `\n` between `\q[...]` tags so the balloon stays compact without vertical overflow.
pub fn build_security_policy_balloon_script_from_snapshot(
    snap: &AgentBoardSnapshot,
    lang: UiLang,
) -> String {
    let esc = |s: &str| morning_briefing::escape_sakura_plain(&redact_agent_secrets(s));
    let p_cnt = snap.always_allowed.len();
    let a_cnt = snap.audit_total.max(snap.recent_audit.len());
    let r_cnt = snap.redacted_audit_count;

    let mut out = match lang {
        UiLang::Ko => format!(
            "\\_q\\0\\s[20]🛡 Sentinel 보안 정책 · 감사 로그 허브\\n상시허가 {p_cnt}건 · 감사 {a_cnt}건 (시크릿 마스킹 {r_cnt}건)"
        ),
        UiLang::Ja => format!(
            "\\_q\\0\\s[20]🛡 Sentinel セキュリティ方針・監査ログハブ\\n常時許可 {p_cnt}件・監査 {a_cnt}件（シークレット保護 {r_cnt}件）"
        ),
        UiLang::En => format!(
            "\\_q\\0\\s[20]🛡 Sentinel Policy & Audit Hub\\nAlways-Allow: {p_cnt} · Audit: {a_cnt} (Secret-Masked: {r_cnt})"
        ),
    };

    if let Some(first_key) = snap.always_allowed.first() {
        let preview_keys: Vec<String> = snap
            .always_allowed
            .iter()
            .take(2)
            .map(|k| esc(&truncate_chars(k, 22)))
            .collect();
        let more = if p_cnt > 2 {
            format!(" +{}", p_cnt - 2)
        } else {
            String::new()
        };
        let rule_line = match lang {
            UiLang::Ko => format!("\\n활성 정책: {}{more}", preview_keys.join(", ")),
            UiLang::Ja => format!("\\n有効方針: {}{more}", preview_keys.join(", ")),
            UiLang::En => format!("\\nActive rules: {}{more}", preview_keys.join(", ")),
        };
        out.push_str(&rule_line);
        if let Some(last) = snap.recent_audit.first() {
            let audit_line = format!(
                "\\n최근: [{}] {} ({})",
                esc(&last.decision),
                esc(&truncate_chars(&last.action_key, 18)),
                esc(&truncate_chars(&last.detail, 24))
            );
            let audit_line = match lang {
                UiLang::Ko => audit_line,
                UiLang::Ja => format!(
                    "\\n最新: [{}] {} ({})",
                    esc(&last.decision),
                    esc(&truncate_chars(&last.action_key, 18)),
                    esc(&truncate_chars(&last.detail, 24))
                ),
                UiLang::En => format!(
                    "\\nLatest: [{}] {} ({})",
                    esc(&last.decision),
                    esc(&truncate_chars(&last.action_key, 18)),
                    esc(&truncate_chars(&last.detail, 24))
                ),
            };
            out.push_str(&audit_line);
        }
        let short_k = esc(&truncate_chars(first_key, 18));
        match lang {
            UiLang::Ko => out.push_str(&format!(
                "\\q[× {short_k} 해제,__agent_revoke_policy_0__]\\q[🧹 상시허가 전체 해제,__agent_clear_policies__]\\q[🛡 칠판 보안 뷰어 열기,__agent_open_security__]\\_q\\e"
            )),
            UiLang::Ja => out.push_str(&format!(
                "\\q[× {short_k} 解除,__agent_revoke_policy_0__]\\q[🧹 常時許可を全解除,__agent_clear_policies__]\\q[🛡 黒板セキュリティ表示,__agent_open_security__]\\_q\\e"
            )),
            UiLang::En => out.push_str(&format!(
                "\\q[× Revoke {short_k},__agent_revoke_policy_0__]\\q[🧹 Clear All Policies,__agent_clear_policies__]\\q[🛡 Open Security Board,__agent_open_security__]\\_q\\e"
            )),
        }
    } else {
        let safe_line = match lang {
            UiLang::Ko => "\\n✓ 활성 상시허가 없음 — 모든 쓰기·외부 작업은 사전 1클릭 승인 보호 중이에요.",
            UiLang::Ja => "\\n✓ 常時許可なし — すべての書込・外部操作は実行前1クリック承認で保護中です。",
            UiLang::En => "\\n✓ Zero Always-Allow rules — all write/external actions require 1-click approval.",
        };
        out.push_str(safe_line);
        match lang {
            UiLang::Ko => out.push_str(
                "\\q[🛡 칠판 보안·감사 뷰어 열기,__agent_open_security__]\\q[🖍 작업 칠판 열기,__agent_open_board__]\\_q\\e",
            ),
            UiLang::Ja => out.push_str(
                "\\q[🛡 黒板セキュリティ・監査表示,__agent_open_security__]\\q[🖍 作業黒板を開く,__agent_open_board__]\\_q\\e",
            ),
            UiLang::En => out.push_str(
                "\\q[🛡 Open Security Inspector,__agent_open_security__]\\q[🖍 Open Chalkboard,__agent_open_board__]\\_q\\e",
            ),
        }
    }
    out
}

pub fn build_security_policy_balloon_script(lang: UiLang) -> String {
    let snap = current_agent_snapshot();
    build_security_policy_balloon_script_from_snapshot(&snap, lang)
}

/// Start a custom multi-step mission on the Chalkboard (used by `/do`, HTTP `/api/agent`, and MCP).
pub fn start_custom_mission(
    title: &str,
    step_titles: &[String],
    permission_for_last: StepPermission,
    action_key: Option<&str>,
    lang: UiLang,
) -> AgentBoardSnapshot {
    let clean_title = redact_agent_secrets(&clean_line(title, 72));
    let final_title = if clean_title.is_empty() {
        match lang {
            UiLang::Ko => "사용자 지정 비서 작업".to_string(),
            UiLang::Ja => "カスタム秘書タスク".to_string(),
            UiLang::En => "Custom Secretary Mission".to_string(),
        }
    } else {
        clean_title
    };

    let raw_steps: Vec<String> = if step_titles.is_empty() {
        match lang {
            UiLang::Ko => vec![
                "요청 문맥 및 로컬 현황 파악".to_string(),
                "실행 계획 정리 및 칠판 기록".to_string(),
                "결과 보고서 작성".to_string(),
            ],
            UiLang::Ja => vec![
                "依頼内容とローカル状況を確認".to_string(),
                "実行計画を黒板へ整理".to_string(),
                "結果レポートを作成".to_string(),
            ],
            UiLang::En => vec![
                "Inspect request & local context".to_string(),
                "Organize action plan on Chalkboard".to_string(),
                "Draft concise mission report".to_string(),
            ],
        }
    } else {
        step_titles
            .iter()
            .take(8)
            .map(|s| redact_agent_secrets(&clean_line(s, 64)))
            .filter(|s| !s.is_empty())
            .collect()
    };

    let total = raw_steps.len().max(1);
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.seq += 1;
        let now = now_stamp();
        let mut steps = Vec::with_capacity(total);
        for (idx, st) in raw_steps.into_iter().enumerate() {
            let is_last = idx + 1 == total;
            let perm = if is_last {
                permission_for_last
            } else {
                StepPermission::ReadOnly
            };
            let status = if idx == 0 {
                StepStatus::Running
            } else {
                StepStatus::Pending
            };
            steps.push(MissionStep {
                id: idx + 1,
                title: st,
                detail: String::new(),
                permission: perm,
                status,
                result: String::new(),
            });
        }

        let mut pending = None;
        let mut mission_status = MissionStatus::Running;
        let mut deferred = None;

        if permission_for_last.requires_approval() {
            let key = action_key.unwrap_or("custom_write").to_string();
            if !g.always_allowed.contains(&key) {
                if let Some(last) = steps.last_mut() {
                    if total == 1 {
                        last.status = StepStatus::WaitingApproval;
                        mission_status = MissionStatus::WaitingApproval;
                        pending = Some(PendingApproval {
                            step_id: last.id,
                            action_key: key.clone(),
                            title: last.title.clone(),
                            summary: match lang {
                                UiLang::Ko => format!("'{}' 실행 전 승인이 필요합니다.", last.title),
                                UiLang::Ja => format!("「{}」の実行前に承認が必要です。", last.title),
                                UiLang::En => format!("Approval required before '{}'.", last.title),
                            },
                            permission: permission_for_last,
                            payload_preview: final_title.clone(),
                            preview_lines: vec![ApprovalDiffLine::new(
                                if permission_for_last == StepPermission::ExternalCall {
                                    ApprovalDiffKind::External
                                } else {
                                    ApprovalDiffKind::Modify
                                },
                                &format!("{key}: {final_title}"),
                            )],
                            reversible: false,
                            target_scope: if permission_for_last == StepPermission::ExternalCall {
                                "external".to_string()
                            } else {
                                "local".to_string()
                            },
                        });
                        deferred = Some(DeferredWriteOp::GenericAck {
                            ok_note: match lang {
                                UiLang::Ko => "사용자 승인으로 실행 완료".to_string(),
                                UiLang::Ja => "ユーザー承認で実行完了".to_string(),
                                UiLang::En => "Approved and executed".to_string(),
                            },
                        });
                    }
                }
            }
        }

        let seq = g.seq;
        g.set_new_mission(AgentMission {
            id: format!("mission-{seq}"),
            preset_id: None,
            title: final_title.clone(),
            status: mission_status,
            started_at: now.clone(),
            updated_at: now,
            steps,
            pending_approval: pending,
            summary_lines: vec![match lang {
                UiLang::Ko => "엔지니어 모드로 칠판에서 실시간 진척을 관리 중입니다.".to_string(),
                UiLang::Ja => "エンジニアモードで黒板に進捗を記録中です。".to_string(),
                UiLang::En => "Tracking live progress on the Engineer Chalkboard.".to_string(),
            }],
        });
        g.deferred_op = deferred;
        g.record_audit("mission_start", "started", &final_title);
        g.snapshot()
    };
    notify_agent_changed(true);
    snap
}

/// Update a specific step status/result on the active Chalkboard mission.
pub fn update_mission_step(
    step_id: usize,
    status: StepStatus,
    result: Option<&str>,
) -> Result<AgentBoardSnapshot, String> {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        let step = g
            .mission
            .steps
            .iter_mut()
            .find(|s| s.id == step_id)
            .ok_or_else(|| format!("step_id {step_id} not found"))?;
        step.status = status;
        if let Some(res) = result {
            step.result = redact_agent_secrets(&clean_line(res, 110));
        }
        g.mission.updated_at = now_stamp();

        if status == StepStatus::Failed {
            g.mission.status = MissionStatus::Failed;
            g.mission.pending_approval = None;
            g.archive_current_if_meaningful();
        } else if status == StepStatus::WaitingApproval {
            g.mission.status = MissionStatus::WaitingApproval;
        } else if g
            .mission
            .steps
            .iter()
            .all(|s| matches!(s.status, StepStatus::Done | StepStatus::Skipped))
        {
            g.mission.status = MissionStatus::Completed;
            g.mission.pending_approval = None;
            g.archive_current_if_meaningful();
        } else if g.mission.pending_approval.is_none() {
            g.mission.status = MissionStatus::Running;
        }
        let step_desc = format!("step #{step_id} -> {status:?}");
        g.record_audit("step_update", "updated", &step_desc);
        g.snapshot()
    };
    notify_agent_changed(false);
    Ok(snap)
}

/// Request explicit user approval on a specific step (Sentinel safety gate).
pub fn request_step_approval(
    step_id: usize,
    action_key: &str,
    summary: &str,
    permission: StepPermission,
    payload_preview: Option<&str>,
) -> Result<AgentBoardSnapshot, String> {
    request_step_approval_with_preview(
        step_id,
        action_key,
        summary,
        permission,
        payload_preview,
        Vec::new(),
        false,
        None,
    )
}

/// Request explicit user approval with structured inline diff/impact preview metadata (`SPEC-AGT-07`).
#[allow(clippy::too_many_arguments)]
pub fn request_step_approval_with_preview(
    step_id: usize,
    action_key: &str,
    summary: &str,
    permission: StepPermission,
    payload_preview: Option<&str>,
    preview_lines: Vec<ApprovalDiffLine>,
    reversible: bool,
    target_scope: Option<&str>,
) -> Result<AgentBoardSnapshot, String> {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        let clean_key = clean_line(action_key, 48);
        let scope_str = target_scope
            .map(|s| clean_line(s, 36))
            .unwrap_or_default();
        let clean_summary = redact_agent_secrets(&clean_line(summary, 110));
        let clean_payload = redact_agent_secrets(&clean_line(payload_preview.unwrap_or(""), 120));
        let clean_preview_lines: Vec<ApprovalDiffLine> = preview_lines
            .into_iter()
            .take(6)
            .map(|l| ApprovalDiffLine::new(l.kind, &l.text))
            .filter(|l| !l.text.is_empty())
            .collect();
        let step_title = g
            .mission
            .steps
            .iter()
            .find(|s| s.id == step_id)
            .map(|s| s.title.clone())
            .ok_or_else(|| format!("step_id {step_id} not found"))?;
        let candidate_pending = PendingApproval {
            step_id,
            action_key: clean_key.clone(),
            title: step_title.clone(),
            summary: clean_summary.clone(),
            permission,
            payload_preview: clean_payload.clone(),
            preview_lines: clean_preview_lines.clone(),
            reversible,
            target_scope: scope_str.clone(),
        };
        let risk_assess = assess_pending_approval(&candidate_pending, UiLang::En);
        let mut budget_auto_note: Option<String> = None;
        let auto_allowed = if !permission.requires_approval() || g.always_allowed.contains(&clean_key)
        {
            true
        } else {
            match crate::agent_budget::try_consume_global_budget(
                &clean_key,
                permission,
                risk_assess.level,
                &scope_str,
                &clean_summary,
            ) {
                crate::agent_budget::BudgetEvalDecision::AutoApproved {
                    remaining_ops,
                    max_ops,
                    ..
                } => {
                    budget_auto_note = Some(format!(
                        "Auto-approved (Budget {remaining_ops}/{max_ops} left)"
                    ));
                    true
                }
                _ => false,
            }
        };
        let step = g
            .mission
            .steps
            .iter_mut()
            .find(|s| s.id == step_id)
            .ok_or_else(|| format!("step_id {step_id} not found"))?;
        step.permission = permission;
        if auto_allowed {
            step.status = StepStatus::Done;
            step.result = if let Some(ref bn) = budget_auto_note {
                bn.clone()
            } else {
                redact_agent_secrets(&clean_line(summary, 90))
            };
            g.mission.updated_at = now_stamp();
            if g.mission
                .steps
                .iter()
                .all(|s| matches!(s.status, StepStatus::Done | StepStatus::Skipped))
            {
                g.mission.status = MissionStatus::Completed;
            }
            if let Some(ref bn) = budget_auto_note {
                g.record_audit(&clean_key, "budget_auto", bn);
                let _ = crate::agent_inbox::push_global_inbox_item(
                    crate::agent_inbox::InboxSource::Mission,
                    crate::agent_inbox::InboxSeverity::Completed,
                    &g.mission.title,
                    &format!("{clean_key}: {bn}"),
                    "/budget",
                );
            } else {
                g.record_audit(&clean_key, "auto_allowed", summary);
            }
        } else {
            step.status = StepStatus::WaitingApproval;
            g.mission.status = MissionStatus::WaitingApproval;
            g.mission.updated_at = now_stamp();
            g.mission.pending_approval = Some(candidate_pending);
            g.deferred_op = Some(DeferredWriteOp::GenericAck {
                ok_note: redact_agent_secrets(&clean_line(summary, 90)),
            });
            g.record_audit(&clean_key, "waiting_approval", summary);
            let _ = crate::agent_inbox::push_global_inbox_item(
                crate::agent_inbox::InboxSource::Mission,
                crate::agent_inbox::InboxSeverity::PendingApproval,
                &g.mission.title,
                summary,
                "/do risk",
            );
        }
        g.snapshot()
    };
    notify_agent_changed(true);
    Ok(snap)
}

/// Run one of the 4 built-in 1-click offline Secretary Playbooks (`< 50ms`, zero network).
pub fn run_secretary_preset(
    preset: SecretaryPreset,
    config_dir: &Path,
    clipboard_text: Option<&str>,
    knowledge_folders: &[String],
    lang: UiLang,
) -> AgentBoardSnapshot {
    let now = now_stamp();
    let title = preset.title(lang).to_string();

    let snap = match preset {
        SecretaryPreset::MorningPrep => {
            let briefing = morning_briefing::collect_morning_briefing(config_dir, lang);
            let wellness = wellness_guard::get_wellness_summary(config_dir, true, 20);
            let event_cnt = briefing.today_events.len();
            let memo_cnt = briefing.open_memos.len();
            let focus_min = briefing.focus.today_focus_mins;

            let mut diary_tasks = Vec::new();
            for ev in briefing.today_events.iter().take(3) {
                diary_tasks.push(format!("[{}] {}", ev.time_label, ev.summary));
            }
            for memo in briefing.open_memos.iter().take(2) {
                diary_tasks.push(memo.text.clone());
            }
            if diary_tasks.is_empty() {
                diary_tasks.push(match lang {
                    UiLang::Ko => "오늘 핵심 목표 1가지 정하기".to_string(),
                    UiLang::Ja => "今日の最優先タスクを1つ決める".to_string(),
                    UiLang::En => "Pick today's #1 priority task".to_string(),
                });
            }

            let summary_lines = vec![
                match lang {
                    UiLang::Ko => format!(
                        "일정 {}건 · 메모 {}건 · 집중 {}분 · 웰니스 {}회",
                        event_cnt, memo_cnt, focus_min, wellness.today_total
                    ),
                    UiLang::Ja => format!(
                        "予定{}件・メモ{}件・集中{}分・健康{}回",
                        event_cnt, memo_cnt, focus_min, wellness.today_total
                    ),
                    UiLang::En => format!(
                        "{} events · {} memos · {}m focus · {} wellness",
                        event_cnt, memo_cnt, focus_min, wellness.today_total
                    ),
                },
                match lang {
                    UiLang::Ko => format!("추출된 오늘 핵심 항목 {}건을 준비했습니다.", diary_tasks.len()),
                    UiLang::Ja => format!("抽出した本日の優先項目{}件を準備しました。", diary_tasks.len()),
                    UiLang::En => format!("Prepared {} prioritized items for today.", diary_tasks.len()),
                },
            ];

            let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
            g.seq += 1;
            let action_key = "diary_sync";
            let mut budget_auto_note: Option<String> = None;
            let auto_allow = g.always_allowed.contains(action_key)
                || match crate::agent_budget::try_consume_global_budget(
                    action_key,
                    StepPermission::WriteLocal,
                    ApprovalRiskLevel::Medium,
                    "task_diary",
                    &title,
                ) {
                    crate::agent_budget::BudgetEvalDecision::AutoApproved {
                        remaining_ops,
                        max_ops,
                        ..
                    } => {
                        budget_auto_note = Some(format!(
                            "Auto-approved (Budget {remaining_ops}/{max_ops} left)"
                        ));
                        true
                    }
                    _ => false,
                };
            if let Some(ref bnote) = budget_auto_note {
                g.record_audit(action_key, "budget_auto", bnote);
                let _ = crate::agent_inbox::push_global_inbox_item(
                    crate::agent_inbox::InboxSource::Mission,
                    crate::agent_inbox::InboxSeverity::Completed,
                    &title,
                    bnote,
                    "/budget",
                );
            }
            let mut steps = vec![
                MissionStep {
                    id: 1,
                    title: match lang {
                        UiLang::Ko => "로컬 일정·메모·집중 통계 수집".to_string(),
                        UiLang::Ja => "予定・メモ・集中統計を収集".to_string(),
                        UiLang::En => "Collect schedule, memos & focus stats".to_string(),
                    },
                    detail: String::new(),
                    permission: StepPermission::ReadOnly,
                    status: StepStatus::Done,
                    result: format!("{event_cnt} events / {memo_cnt} memos / {focus_min}m"),
                },
                MissionStep {
                    id: 2,
                    title: match lang {
                        UiLang::Ko => "20-20-20 웰니스 컨디션 점검".to_string(),
                        UiLang::Ja => "20-20-20 ウェルネス状態確認".to_string(),
                        UiLang::En => "Check 20-20-20 wellness streak".to_string(),
                    },
                    detail: String::new(),
                    permission: StepPermission::ReadOnly,
                    status: StepStatus::Done,
                    result: format!(
                        "today {} / streak {}d",
                        wellness.today_total, wellness.streak_days
                    ),
                },
                MissionStep {
                    id: 3,
                    title: match lang {
                        UiLang::Ko => "오늘 우선순위 브리핑 초안 구성".to_string(),
                        UiLang::Ja => "本日の優先ブリーフィング作成".to_string(),
                        UiLang::En => "Draft today's priority briefing".to_string(),
                    },
                    detail: String::new(),
                    permission: StepPermission::ReadOnly,
                    status: StepStatus::Done,
                    result: format!("{} items ready", diary_tasks.len()),
                },
                MissionStep {
                    id: 4,
                    title: match lang {
                        UiLang::Ko => "오늘 우선순위를 작업 일기에 반영".to_string(),
                        UiLang::Ja => "優先項目を作業日記へ反映".to_string(),
                        UiLang::En => "Save priorities into Task Diary".to_string(),
                    },
                    detail: String::new(),
                    permission: StepPermission::WriteLocal,
                    status: if auto_allow {
                        StepStatus::Done
                    } else {
                        StepStatus::WaitingApproval
                    },
                    result: if auto_allow {
                        "Auto-saved (always_allowed)".to_string()
                    } else {
                        String::new()
                    },
                },
            ];

            let (mission_status, pending, deferred) = if auto_allow {
                let _ = task_diary::plan_diary_tasks(&title, &diary_tasks);
                steps[3].result = format!("Saved {} tasks", diary_tasks.len());
                (MissionStatus::Completed, None, None)
            } else {
                let mut diff_lines: Vec<ApprovalDiffLine> = diary_tasks
                    .iter()
                    .take(3)
                    .map(|t| ApprovalDiffLine::new(ApprovalDiffKind::Add, &format!("[Task Diary] {t}")))
                    .collect();
                if diary_tasks.len() > 3 {
                    diff_lines.push(ApprovalDiffLine::new(
                        ApprovalDiffKind::Context,
                        &format!("... +{} more items -> ~/.nanikaai/diary_history.json", diary_tasks.len() - 3),
                    ));
                }
                (
                    MissionStatus::WaitingApproval,
                    Some(PendingApproval {
                        step_id: 4,
                        action_key: action_key.to_string(),
                        title: steps[3].title.clone(),
                        summary: match lang {
                            UiLang::Ko => format!(
                                "오늘 정리된 {}개 항목을 작업 일기(Task Diary)에 저장할까요?",
                                diary_tasks.len()
                            ),
                            UiLang::Ja => format!(
                                "整理した{}件の項目を作業日記へ保存しますか？",
                                diary_tasks.len()
                            ),
                            UiLang::En => format!(
                                "Save {} prioritized items to Task Diary?",
                                diary_tasks.len()
                            ),
                        },
                        permission: StepPermission::WriteLocal,
                        payload_preview: diary_tasks.join(" / "),
                        preview_lines: diff_lines,
                        reversible: true,
                        target_scope: "task_diary".to_string(),
                    }),
                    Some(DeferredWriteOp::CommitDiary {
                        title: title.clone(),
                        tasks: diary_tasks,
                    }),
                )
            };

            let seq = g.seq;
            g.set_new_mission(AgentMission {
                id: format!("preset-morning-{seq}"),
                preset_id: Some(preset.id().to_string()),
                title: title.clone(),
                status: mission_status,
                started_at: now.clone(),
                updated_at: now,
                steps,
                pending_approval: pending,
                summary_lines,
            });
            g.deferred_op = deferred;
            g.record_audit("preset_morning_prep", "executed", &title);
            g.snapshot()
        }

        SecretaryPreset::ClipboardTriage => {
            let raw_clip = clipboard_text.unwrap_or("").trim();
            let redacted = redact_agent_secrets(raw_clip);
            let parsed = if redacted.is_empty() {
                Err("empty".to_string())
            } else {
                quick_capture::parse_brain_dump(&redacted, Some(&title), CaptureTarget::Auto)
            };

            let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
            g.seq += 1;
            let action_key = "quick_capture";
            let mut budget_auto_note: Option<String> = None;
            let auto_allow = g.always_allowed.contains(action_key)
                || (parsed.is_ok()
                    && match crate::agent_budget::try_consume_global_budget(
                        action_key,
                        StepPermission::WriteLocal,
                        ApprovalRiskLevel::Medium,
                        "diary_and_memos",
                        &title,
                    ) {
                        crate::agent_budget::BudgetEvalDecision::AutoApproved {
                            remaining_ops,
                            max_ops,
                            ..
                        } => {
                            budget_auto_note = Some(format!(
                                "Auto-approved (Budget {remaining_ops}/{max_ops} left)"
                            ));
                            true
                        }
                        _ => false,
                    });
            if let Some(ref bnote) = budget_auto_note {
                g.record_audit(action_key, "budget_auto", bnote);
                let _ = crate::agent_inbox::push_global_inbox_item(
                    crate::agent_inbox::InboxSource::Mission,
                    crate::agent_inbox::InboxSeverity::Completed,
                    &title,
                    bnote,
                    "/budget",
                );
            }

            match parsed {
                Ok(plan) => {
                    let task_n = plan.diary_tasks.len();
                    let memo_n = plan.memo_items.len();
                    let secret_n = plan.redacted_secret_lines;
                    let summary_lines = vec![match lang {
                        UiLang::Ko => format!(
                            "할 일 {}건 · 메모 {}건 추출 (민감정보 {}건 자동 차단)",
                            task_n, memo_n, secret_n
                        ),
                        UiLang::Ja => format!(
                            "タスク{}件・メモ{}件を抽出（機密{}件を自動マスク）",
                            task_n, memo_n, secret_n
                        ),
                        UiLang::En => format!(
                            "Extracted {} tasks · {} memos ({} secrets redacted)",
                            task_n, memo_n, secret_n
                        ),
                    }];

                    let mut steps = vec![
                        MissionStep {
                            id: 1,
                            title: match lang {
                                UiLang::Ko => "클립보드 텍스트 검사 및 민감정보 마스킹".to_string(),
                                UiLang::Ja => "クリップボード検査・機密情報マスク".to_string(),
                                UiLang::En => "Inspect clipboard & redact secrets".to_string(),
                            },
                            detail: String::new(),
                            permission: StepPermission::ReadOnly,
                            status: StepStatus::Done,
                            result: format!("{} chars / {} redacted", redacted.chars().count(), secret_n),
                        },
                        MissionStep {
                            id: 2,
                            title: match lang {
                                UiLang::Ko => "할 일·메모 항목 구조화 파싱".to_string(),
                                UiLang::Ja => "タスク・メモ項目を構造化解析".to_string(),
                                UiLang::En => "Parse tasks & memo candidates".to_string(),
                            },
                            detail: String::new(),
                            permission: StepPermission::ReadOnly,
                            status: StepStatus::Done,
                            result: format!("{task_n} tasks / {memo_n} memos"),
                        },
                        MissionStep {
                            id: 3,
                            title: match lang {
                                UiLang::Ko => "작업 일기·포스트잇 메모에 저장".to_string(),
                                UiLang::Ja => "作業日記・付箋メモへ保存".to_string(),
                                UiLang::En => "Commit items to Diary & Memos".to_string(),
                            },
                            detail: String::new(),
                            permission: StepPermission::WriteLocal,
                            status: if auto_allow {
                                StepStatus::Done
                            } else {
                                StepStatus::WaitingApproval
                            },
                            result: String::new(),
                        },
                    ];

                    let (mission_status, pending, deferred) = if auto_allow {
                        let _ = quick_capture::execute_quick_capture(&plan, config_dir, false);
                        steps[2].result = format!("Committed {task_n} tasks / {memo_n} memos");
                        (MissionStatus::Completed, None, None)
                    } else {
                        let mut clip_diffs = Vec::new();
                        for t in plan.diary_tasks.iter().take(2) {
                            clip_diffs.push(ApprovalDiffLine::new(
                                ApprovalDiffKind::Add,
                                &format!("[Diary] {t}"),
                            ));
                        }
                        for m_item in plan.memo_items.iter().take(2) {
                            clip_diffs.push(ApprovalDiffLine::new(
                                ApprovalDiffKind::Add,
                                &format!("[Memo] {m_item}"),
                            ));
                        }
                        if secret_n > 0 {
                            clip_diffs.push(ApprovalDiffLine::new(
                                ApprovalDiffKind::External,
                                &format!("[Sentinel] {secret_n} secret line(s) auto-masked [REDACTED]"),
                            ));
                        }
                        (
                            MissionStatus::WaitingApproval,
                            Some(PendingApproval {
                                step_id: 3,
                                action_key: action_key.to_string(),
                                title: steps[2].title.clone(),
                                summary: match lang {
                                    UiLang::Ko => format!(
                                        "추출된 할 일 {}건과 메모 {}건을 저장할까요?",
                                        task_n, memo_n
                                    ),
                                    UiLang::Ja => format!(
                                        "抽出したタスク{}件・メモ{}件を保存しますか？",
                                        task_n, memo_n
                                    ),
                                    UiLang::En => format!(
                                        "Save {} tasks and {} memos locally?",
                                        task_n, memo_n
                                    ),
                                },
                                permission: StepPermission::WriteLocal,
                                payload_preview: clean_line(&redacted, 100),
                                preview_lines: clip_diffs,
                                reversible: false,
                                target_scope: "diary_and_memos".to_string(),
                            }),
                            Some(DeferredWriteOp::CommitQuickCapture {
                                raw_text: redacted,
                                title: title.clone(),
                            }),
                        )
                    };

                    let seq = g.seq;
                    g.set_new_mission(AgentMission {
                        id: format!("preset-clip-{seq}"),
                        preset_id: Some(preset.id().to_string()),
                        title: title.clone(),
                        status: mission_status,
                        started_at: now.clone(),
                        updated_at: now,
                        steps,
                        pending_approval: pending,
                        summary_lines,
                    });
                    g.deferred_op = deferred;
                }
                Err(_) => {
                    let seq = g.seq;
                    g.set_new_mission(AgentMission {
                        id: format!("preset-clip-{seq}"),
                        preset_id: Some(preset.id().to_string()),
                        title: title.clone(),
                        status: MissionStatus::Completed,
                        started_at: now.clone(),
                        updated_at: now,
                        steps: vec![MissionStep {
                            id: 1,
                            title: match lang {
                                UiLang::Ko => "클립보드 텍스트 확인".to_string(),
                                UiLang::Ja => "クリップボード内容を確認".to_string(),
                                UiLang::En => "Inspect clipboard text".to_string(),
                            },
                            detail: String::new(),
                            permission: StepPermission::ReadOnly,
                            status: StepStatus::Done,
                            result: match lang {
                                UiLang::Ko => "비어 있음 (복사 후 다시 실행)".to_string(),
                                UiLang::Ja => "空です（コピー後に再実行）".to_string(),
                                UiLang::En => "Empty (copy notes & retry)".to_string(),
                            },
                        }],
                        pending_approval: None,
                        summary_lines: vec![match lang {
                            UiLang::Ko => "할 일·메모 텍스트를 복사한 뒤 [📥 클립 정리]를 눌러주세요.".to_string(),
                            UiLang::Ja => "テキストをコピーしてから [📥 クリップ] を押してください。".to_string(),
                            UiLang::En => "Copy notes or tasks, then click [📥 Clipboard].".to_string(),
                        }],
                    });
                    g.deferred_op = None;
                }
            }
            g.record_audit("preset_clipboard_triage", "executed", &title);
            g.snapshot()
        }

        SecretaryPreset::KnowledgeAudit => {
            let folder_cnt = knowledge_folders.len();
            let (doc_cnt, chunk_cnt) = if knowledge_folders.is_empty() {
                (0usize, 0usize)
            } else {
                let idx = local_rag::get_or_refresh_knowledge_index(knowledge_folders, false);
                (idx.stats.file_count, idx.stats.chunk_count)
            };

            let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
            g.seq += 1;
            let steps = vec![
                MissionStep {
                    id: 1,
                    title: match lang {
                        UiLang::Ko => "등록된 로컬 지식 폴더 경로 점검".to_string(),
                        UiLang::Ja => "登録ローカル知識フォルダ確認".to_string(),
                        UiLang::En => "Verify configured knowledge folders".to_string(),
                    },
                    detail: String::new(),
                    permission: StepPermission::ReadOnly,
                    status: StepStatus::Done,
                    result: format!("{folder_cnt} folders"),
                },
                MissionStep {
                    id: 2,
                    title: match lang {
                        UiLang::Ko => "문서·청크 인덱스 무결성 및 최신화 점검".to_string(),
                        UiLang::Ja => "文書・チャンク索引の鮮度確認".to_string(),
                        UiLang::En => "Audit indexed docs & chunk freshness".to_string(),
                    },
                    detail: String::new(),
                    permission: StepPermission::ReadOnly,
                    status: StepStatus::Done,
                    result: format!("{doc_cnt} docs / {chunk_cnt} chunks"),
                },
                MissionStep {
                    id: 3,
                    title: match lang {
                        UiLang::Ko => "읽기 전용 자동 보고 완료".to_string(),
                        UiLang::Ja => "読取専用の自動レポート完了".to_string(),
                        UiLang::En => "Read-only audit report complete".to_string(),
                    },
                    detail: String::new(),
                    permission: StepPermission::ReadOnly,
                    status: StepStatus::Done,
                    result: "OK (0 writes)".to_string(),
                },
            ];
            let summary_lines = vec![match lang {
                UiLang::Ko => if folder_cnt == 0 {
                    "지식 폴더 미등록: 설정 → 연동 탭에서 로컬 노트 폴더를 추가해 보세요.".to_string()
                } else {
                    format!("지식 폴더 {folder_cnt}개 · 문서 {doc_cnt}건 · 검색 청크 {chunk_cnt}건 정상!")
                },
                UiLang::Ja => if folder_cnt == 0 {
                    "知識フォルダ未登録：設定→連携タブからローカルフォルダを追加できます。".to_string()
                } else {
                    format!("知識フォルダ{folder_cnt}件・文書{doc_cnt}件・検索チャンク{chunk_cnt}件 正常！")
                },
                UiLang::En => if folder_cnt == 0 {
                    "No knowledge folders yet: add local notes under Settings -> Integrations.".to_string()
                } else {
                    format!("{folder_cnt} folders · {doc_cnt} docs · {chunk_cnt} chunks indexed.")
                },
            }];

            let seq = g.seq;
            g.set_new_mission(AgentMission {
                id: format!("preset-notes-{seq}"),
                preset_id: Some(preset.id().to_string()),
                title: title.clone(),
                status: MissionStatus::Completed,
                started_at: now.clone(),
                updated_at: now,
                steps,
                pending_approval: None,
                summary_lines,
            });
            g.deferred_op = None;
            g.record_audit("preset_knowledge_audit", "auto_completed", &title);
            g.snapshot()
        }

        SecretaryPreset::DailyWrapup => {
            let focus = focus_stats::current_focus_summary();
            let wellness = wellness_guard::get_wellness_summary(config_dir, true, 20);
            let diary = task_diary::current_diary();
            let done_tasks = diary.completed_count();
            let total_tasks = diary.tasks.len();

            let wrapup_md = format!(
                "# Daily Wrap-up ({})\n\n- Focus: {}m ({} sessions, {}d streak)\n- 20-20-20 Wellness: {} completed ({} eye / {} water / {} stretch)\n- Task Diary: {}/{} completed\n",
                wellness.today_date,
                focus.today_focus_mins,
                focus.today_sessions,
                focus.current_streak_days,
                wellness.today_total,
                wellness.today_eye_rests,
                wellness.today_hydrations,
                wellness.today_stretches,
                done_tasks,
                total_tasks
            );

            let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
            g.seq += 1;
            let action_key = "wrapup_export";
            let mut budget_auto_note: Option<String> = None;
            let auto_allow = g.always_allowed.contains(action_key)
                || match crate::agent_budget::try_consume_global_budget(
                    action_key,
                    StepPermission::WriteLocal,
                    ApprovalRiskLevel::Low,
                    "clipboard",
                    &title,
                ) {
                    crate::agent_budget::BudgetEvalDecision::AutoApproved {
                        remaining_ops,
                        max_ops,
                        ..
                    } => {
                        budget_auto_note = Some(format!(
                            "Auto-approved (Budget {remaining_ops}/{max_ops} left)"
                        ));
                        true
                    }
                    _ => false,
                };
            if let Some(ref bnote) = budget_auto_note {
                g.record_audit(action_key, "budget_auto", bnote);
                let _ = crate::agent_inbox::push_global_inbox_item(
                    crate::agent_inbox::InboxSource::Mission,
                    crate::agent_inbox::InboxSeverity::Completed,
                    &title,
                    bnote,
                    "/budget",
                );
            }

            let mut steps = vec![
                MissionStep {
                    id: 1,
                    title: match lang {
                        UiLang::Ko => "오늘 포모도로 집중 시간·연속 기록 집계".to_string(),
                        UiLang::Ja => "本日のポモドーロ集中・連続記録集計".to_string(),
                        UiLang::En => "Aggregate today's Pomodoro focus & streak".to_string(),
                    },
                    detail: String::new(),
                    permission: StepPermission::ReadOnly,
                    status: StepStatus::Done,
                    result: format!("{}m ({}d streak)", focus.today_focus_mins, focus.current_streak_days),
                },
                MissionStep {
                    id: 2,
                    title: match lang {
                        UiLang::Ko => "20-20-20 웰니스 실천 현황 집계".to_string(),
                        UiLang::Ja => "20-20-20 ウェルネス達成数集計".to_string(),
                        UiLang::En => "Aggregate 20-20-20 wellness check-ins".to_string(),
                    },
                    detail: String::new(),
                    permission: StepPermission::ReadOnly,
                    status: StepStatus::Done,
                    result: format!("{} done", wellness.today_total),
                },
                MissionStep {
                    id: 3,
                    title: match lang {
                        UiLang::Ko => "작업 일기 완료율 확인".to_string(),
                        UiLang::Ja => "作業日記の完了率を確認".to_string(),
                        UiLang::En => "Check Task Diary completion rate".to_string(),
                    },
                    detail: String::new(),
                    permission: StepPermission::ReadOnly,
                    status: StepStatus::Done,
                    result: format!("{done_tasks}/{total_tasks} tasks"),
                },
                MissionStep {
                    id: 4,
                    title: match lang {
                        UiLang::Ko => "하루 마감 Markdown 리포트 내보내기".to_string(),
                        UiLang::Ja => "1日の締めMarkdownレポート出力".to_string(),
                        UiLang::En => "Export daily wrap-up Markdown report".to_string(),
                    },
                    detail: String::new(),
                    permission: StepPermission::WriteLocal,
                    status: if auto_allow {
                        StepStatus::Done
                    } else {
                        StepStatus::WaitingApproval
                    },
                    result: String::new(),
                },
            ];

            let (mission_status, pending, deferred) = if auto_allow {
                g.last_exported_markdown = Some(wrapup_md);
                steps[3].result = "Ready for clipboard".to_string();
                (MissionStatus::Completed, None, None)
            } else {
                let wrapup_preview = format!(
                    "Focus {}m · Wellness {} · Tasks {}/{}",
                    focus.today_focus_mins, wellness.today_total, done_tasks, total_tasks
                );
                (
                    MissionStatus::WaitingApproval,
                    Some(PendingApproval {
                        step_id: 4,
                        action_key: action_key.to_string(),
                        title: steps[3].title.clone(),
                        summary: match lang {
                            UiLang::Ko => "하루 마감 Markdown 리포트를 생성해 클립보드로 내보낼까요?".to_string(),
                            UiLang::Ja => "1日の締めMarkdownレポートを出力してコピーしますか？".to_string(),
                            UiLang::En => "Export daily wrap-up Markdown to clipboard?".to_string(),
                        },
                        permission: StepPermission::WriteLocal,
                        payload_preview: wrapup_preview.clone(),
                        preview_lines: vec![
                            ApprovalDiffLine::new(
                                ApprovalDiffKind::Add,
                                &format!("[Clipboard] Daily Wrap-Up Markdown ({wrapup_preview})"),
                            ),
                            ApprovalDiffLine::new(
                                ApprovalDiffKind::Context,
                                "Zero disk files modified · secret-redacted output",
                            ),
                        ],
                        reversible: true,
                        target_scope: "clipboard".to_string(),
                    }),
                    Some(DeferredWriteOp::ExportWrapupMarkdown {
                        markdown: wrapup_md,
                    }),
                )
            };

            let seq = g.seq;
            g.set_new_mission(AgentMission {
                id: format!("preset-wrapup-{seq}"),
                preset_id: Some(preset.id().to_string()),
                title: title.clone(),
                status: mission_status,
                started_at: now.clone(),
                updated_at: now,
                steps,
                pending_approval: pending,
                summary_lines: vec![match lang {
                    UiLang::Ko => format!(
                        "집중 {}분 · 웰니스 {}회 · 작업 {}/{} 완료 — 오늘도 수고하셨습니다!",
                        focus.today_focus_mins, wellness.today_total, done_tasks, total_tasks
                    ),
                    UiLang::Ja => format!(
                        "集中{}分・健康{}回・タスク{}/{}完了 — 今日もお疲れさまでした！",
                        focus.today_focus_mins, wellness.today_total, done_tasks, total_tasks
                    ),
                    UiLang::En => format!(
                        "{}m focus · {} wellness · {}/{} tasks — great job today!",
                        focus.today_focus_mins, wellness.today_total, done_tasks, total_tasks
                    ),
                }],
            });
            g.deferred_op = deferred;
            g.record_audit("preset_daily_wrapup", "executed", &title);
            g.snapshot()
        }
    };

    notify_agent_changed(true);
    snap
}

/// Resolve the active pending approval (`allow=true` executes the deferred write op; `always_allow=true` persists policy).
pub fn resolve_pending_approval(
    allow: bool,
    always_allow: bool,
    config_dir: Option<&Path>,
    lang: UiLang,
) -> Result<AgentBoardSnapshot, String> {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        let pending = g
            .mission
            .pending_approval
            .take()
            .ok_or_else(|| "No pending approval on Chalkboard.".to_string())?;
        let deferred = g.deferred_op.take();

        if allow {
            if always_allow {
                g.always_allowed.insert(pending.action_key.clone());
                g.save_policy();
            }
            let exec_result = match deferred {
                Some(DeferredWriteOp::CommitDiary { title, tasks }) => {
                    let _ = task_diary::plan_diary_tasks(&title, &tasks);
                    let n = tasks.len();
                    match lang {
                        UiLang::Ko => format!("작업 일기 {n}건 저장 완료"),
                        UiLang::Ja => format!("作業日記へ{n}件保存完了"),
                        UiLang::En => format!("Saved {n} items to Task Diary"),
                    }
                }
                Some(DeferredWriteOp::CommitQuickCapture { raw_text, title }) => {
                    if let Some(dir) = config_dir {
                        match quick_capture::parse_brain_dump(
                            &raw_text,
                            Some(&title),
                            CaptureTarget::Auto,
                        ) {
                            Ok(plan) => {
                                let res = quick_capture::execute_quick_capture(&plan, dir, false);
                                format!(
                                    "Saved {} tasks / {} memos",
                                    res.diary_planned_count, res.memos_added_count
                                )
                            }
                            Err(e) => format!("Skipped: {e}"),
                        }
                    } else {
                        "Approved (dry-run)".to_string()
                    }
                }
                Some(DeferredWriteOp::ExportWrapupMarkdown { markdown }) => {
                    g.last_exported_markdown = Some(markdown);
                    match lang {
                        UiLang::Ko => "Markdown 리포트 내보내기 완료".to_string(),
                        UiLang::Ja => "Markdownレポート出力完了".to_string(),
                        UiLang::En => "Exported Markdown report".to_string(),
                    }
                }
                Some(DeferredWriteOp::GenericAck { ok_note }) => ok_note,
                None => match lang {
                    UiLang::Ko => "승인 완료".to_string(),
                    UiLang::Ja => "承認完了".to_string(),
                    UiLang::En => "Approved".to_string(),
                },
            };

            if let Some(step) = g
                .mission
                .steps
                .iter_mut()
                .find(|s| s.id == pending.step_id)
            {
                step.status = StepStatus::Done;
                step.result = redact_agent_secrets(&clean_line(&exec_result, 96));
            }
            g.mission.updated_at = now_stamp();
            if g.mission
                .steps
                .iter()
                .all(|s| matches!(s.status, StepStatus::Done | StepStatus::Skipped))
            {
                g.mission.status = MissionStatus::Completed;
                g.archive_current_if_meaningful();
            } else {
                g.mission.status = MissionStatus::Running;
            }
            let decision = if always_allow {
                "always_allowed"
            } else {
                "approved"
            };
            g.record_audit(&pending.action_key, decision, &exec_result);
            let _ = crate::agent_inbox::push_global_inbox_item(
                crate::agent_inbox::InboxSource::Mission,
                crate::agent_inbox::InboxSeverity::Completed,
                &g.mission.title,
                &exec_result,
                "/do history",
            );
        } else {
            if let Some(step) = g
                .mission
                .steps
                .iter_mut()
                .find(|s| s.id == pending.step_id)
            {
                step.status = StepStatus::Skipped;
                step.result = match lang {
                    UiLang::Ko => "사용자 거절로 건너뜀".to_string(),
                    UiLang::Ja => "ユーザー却下でスキップ".to_string(),
                    UiLang::En => "Skipped (rejected by user)".to_string(),
                };
            }
            g.mission.updated_at = now_stamp();
            if g.mission
                .steps
                .iter()
                .all(|s| matches!(s.status, StepStatus::Done | StepStatus::Skipped))
            {
                g.mission.status = MissionStatus::Completed;
            } else {
                g.mission.status = MissionStatus::Cancelled;
            }
            g.archive_current_if_meaningful();
            g.record_audit(&pending.action_key, "rejected", &pending.title);
            let _ = crate::agent_inbox::push_global_inbox_item(
                crate::agent_inbox::InboxSource::Mission,
                crate::agent_inbox::InboxSeverity::Info,
                &pending.title,
                "Sentinel approval rejected by user",
                "/policy",
            );
        }

        g.snapshot()
    };
    notify_agent_changed(false);
    Ok(snap)
}

pub fn cancel_active_mission(lang: UiLang) -> AgentBoardSnapshot {
    let snap = {
        let mut g = global_agent_slot().lock().unwrap_or_else(|e| e.into_inner());
        g.mission.pending_approval = None;
        g.deferred_op = None;
        g.mission.status = MissionStatus::Cancelled;
        g.mission.updated_at = now_stamp();
        for s in &mut g.mission.steps {
            if matches!(s.status, StepStatus::Running | StepStatus::WaitingApproval) {
                s.status = StepStatus::Skipped;
                s.result = match lang {
                    UiLang::Ko => "중단됨".to_string(),
                    UiLang::Ja => "中断".to_string(),
                    UiLang::En => "Cancelled".to_string(),
                };
            }
        }
        let title = g.mission.title.clone();
        g.archive_current_if_meaningful();
        g.record_audit("mission_cancel", "cancelled", &title);
        g.snapshot()
    };
    notify_agent_changed(false);
    snap
}

/// Export the current Chalkboard mission and recent audit log to clean Markdown (secrets redacted).
pub fn export_mission_markdown(snap: &AgentBoardSnapshot, lang: UiLang) -> String {
    let m = &snap.mission;
    let hdr = match lang {
        UiLang::Ko => "AI 비서 칠판 작업 리포트",
        UiLang::Ja => "AI秘書 黒板タスクレポート",
        UiLang::En => "AI Secretary Chalkboard Report",
    };
    let mut out = String::new();
    out.push_str(&format!("# {hdr}: {}\n\n", if m.title.is_empty() { "-" } else { &m.title }));
    out.push_str(&format!(
        "- Status: {} ({}% · {}/{})\n- Updated: {}\n\n",
        m.status.label(lang),
        m.progress_pct(),
        m.completed_count(),
        m.steps.len(),
        m.updated_at
    ));
    for step in &m.steps {
        let box_md = match step.status {
            StepStatus::Done => "[x]",
            StepStatus::Running => "[~]",
            StepStatus::WaitingApproval => "[!]",
            StepStatus::Skipped => "[-]",
            StepStatus::Failed => "[x]",
            StepStatus::Pending => "[ ]",
        };
        if step.result.is_empty() {
            out.push_str(&format!("- {box_md} {}. {}\n", step.id, step.title));
        } else {
            out.push_str(&format!(
                "- {box_md} {}. {} — {}\n",
                step.id, step.title, step.result
            ));
        }
    }
    if let Some(ref pend) = m.pending_approval {
        let assess = assess_pending_approval(pend, UiLang::En);
        out.push_str("\n## Pending Approval & Risk Preview\n");
        out.push_str(&format!(
            "- Risk: **{}** (Trust {}/100, Reversible: {}, Scope: {})\n",
            assess.level.short_code(),
            assess.trust_score,
            if assess.reversible { "yes" } else { "no" },
            assess.scope_badge
        ));
        out.push_str(&format!("- Action: `{}` — {}\n", pend.action_key, pend.summary));
        out.push_str(&format!("- Reason: {}\n", assess.reason));
        if !assess.diff_lines.is_empty() {
            out.push_str("\n```diff\n");
            for dl in &assess.diff_lines {
                out.push_str(&dl.formatted());
                out.push('\n');
            }
            out.push_str("```\n");
        }
    }
    if !m.summary_lines.is_empty() {
        out.push_str("\n## Summary\n");
        for line in &m.summary_lines {
            out.push_str(&format!("- {line}\n"));
        }
    }
    redact_agent_secrets(&out)
}

/// JSON payload for `nanikaai://agent/approval` MCP resource & `inspect_approval` API action (`SPEC-AGT-07`).
pub fn pending_approval_json(snap: &AgentBoardSnapshot, lang: UiLang) -> Value {
    if let Some(ref pend) = snap.mission.pending_approval {
        let assess = assess_pending_approval(pend, lang);
        json!({
            "ok": true,
            "has_pending": true,
            "mission_id": snap.mission.id,
            "mission_title": snap.mission.title,
            "pending_approval": pend,
            "risk_assessment": assess,
        })
    } else {
        json!({
            "ok": true,
            "has_pending": false,
            "mission_id": snap.mission.id,
            "mission_title": snap.mission.title,
            "pending_approval": Value::Null,
            "risk_assessment": Value::Null,
        })
    }
}

/// Zero-scroll balloon inspection card for `/do risk` (`SPEC-AGT-07`).
pub fn build_approval_inspect_balloon_script(snap: &AgentBoardSnapshot, lang: UiLang) -> String {
    let esc = |s: &str| morning_briefing::escape_sakura_plain(s);
    if let Some(ref pend) = snap.mission.pending_approval {
        let assess = assess_pending_approval(pend, lang);
        let diff_summary: String = assess
            .diff_lines
            .iter()
            .take(3)
            .map(|l| esc(&truncate_chars(&l.formatted(), 56)))
            .collect::<Vec<_>>()
            .join("\\n");
        match lang {
            UiLang::Ko => format!(
                "\\_q\\0\\s[20]🛡 Sentinel 승인 위험 진단 [{} · 신뢰 {}/100 | {}]\\n대상: {}\\n{}\\n{}\\q[✓ 허용,__agent_approve_once__]\\q[× 거절,__agent_reject__]\\q[🖍 칠판 열기,__agent_open_board__]\\_q\\e",
                assess.level.label(lang),
                assess.trust_score,
                esc(&assess.scope_badge),
                esc(&truncate_chars(&pend.summary, 52)),
                diff_summary,
                esc(&assess.reason),
            ),
            UiLang::Ja => format!(
                "\\_q\\0\\s[20]🛡 Sentinel 承認リスク診断 [{} · 信頼 {}/100 | {}]\\n対象: {}\\n{}\\n{}\\q[✓ 許可,__agent_approve_once__]\\q[× 却下,__agent_reject__]\\q[🖍 黒板を開く,__agent_open_board__]\\_q\\e",
                assess.level.label(lang),
                assess.trust_score,
                esc(&assess.scope_badge),
                esc(&truncate_chars(&pend.summary, 52)),
                diff_summary,
                esc(&assess.reason),
            ),
            UiLang::En => format!(
                "\\_q\\0\\s[20]🛡 Sentinel Approval Risk [{} · Trust {}/100 | {}]\\nTarget: {}\\n{}\\n{}\\q[✓ Allow,__agent_approve_once__]\\q[× Reject,__agent_reject__]\\q[🖍 Open Chalkboard,__agent_open_board__]\\_q\\e",
                assess.level.label(lang),
                assess.trust_score,
                esc(&assess.scope_badge),
                esc(&truncate_chars(&pend.summary, 52)),
                diff_summary,
                esc(&assess.reason),
            ),
        }
    } else {
        match lang {
            UiLang::Ko => "\\_q\\0\\s[20]🛡 현재 승인 대기 중인 작업이 없어요. 안전하게 대기 중입니다!\\q[🖍 칠판 열기,__agent_open_board__]\\q[🛡 보안 정책,__agent_open_security__]\\_q\\e".to_string(),
            UiLang::Ja => "\\_q\\0\\s[20]🛡 現在、承認待ちの作業はありません。安全に待機中です！\\q[🖍 黒板を開く,__agent_open_board__]\\q[🛡 セキュリティ方針,__agent_open_security__]\\_q\\e".to_string(),
            UiLang::En => "\\_q\\0\\s[20]🛡 No pending approvals right now — everything is clean!\\q[🖍 Open Chalkboard,__agent_open_board__]\\q[🛡 Security Policy,__agent_open_security__]\\_q\\e".to_string(),
        }
    }
}

pub fn agent_snapshot_json(snap: &AgentBoardSnapshot) -> Value {
    let pending_risk = snap
        .mission
        .pending_approval
        .as_ref()
        .map(|p| assess_pending_approval(p, UiLang::En));
    json!({
        "mission": snap.mission,
        "pending_risk_assessment": pending_risk,
        "engineer_mode_auto": snap.engineer_mode_auto,
        "progress_pct": snap.mission.progress_pct(),
        "completed_steps": snap.mission.completed_count(),
        "total_steps": snap.mission.steps.len(),
        "history_count": snap.history_count,
        "history_index": snap.history_index,
        "viewing_history": snap.viewing_history,
        "history_pos": snap.history_pos,
        "history_total": snap.history_total,
        "security_view": snap.security_view,
        "policy_count": snap.always_allowed.len(),
        "audit_total": snap.audit_total,
        "redacted_audit_count": snap.redacted_audit_count,
        "history": list_mission_history_summaries(),
        "recent_audit": snap.recent_audit,
        "always_allowed": snap.always_allowed,
        "presets": SecretaryPreset::ALL.iter().map(|p| json!({
            "id": p.id(),
            "label_ko": p.chip_label(UiLang::Ko),
            "label_ja": p.chip_label(UiLang::Ja),
            "label_en": p.chip_label(UiLang::En),
        })).collect::<Vec<_>>(),
    })
}

/// Build a concise Sakura/Unyu Engineer Mode speech balloon report (never spamming repeated steps;
/// puts progress on the Chalkboard and only shows concise summary + 1-click approval buttons if needed).
pub fn build_mission_report_script(snap: &AgentBoardSnapshot, lang: UiLang) -> String {
    let m = &snap.mission;
    let esc = |s: &str| morning_briefing::escape_sakura_plain(s);
    if let Some(ref pend) = m.pending_approval {
        let assess = assess_pending_approval(pend, lang);
        let preview_line = assess
            .diff_lines
            .first()
            .map(|l| esc(&truncate_chars(&l.formatted(), 30)))
            .unwrap_or_else(|| esc(&truncate_chars(&pend.summary, 30)));
        return match lang {
            UiLang::Ko => format!(
                "\\_q\\0\\s[20]⛑ [{} · {} | {}] ({}/{})\\n{}\\q[✓ 허용,__agent_approve_once__]\\q[✓ 항상 허용,__agent_approve_always__]\\q[× 거절,__agent_reject__]\\q[🖍 칠판 열기,__agent_open_board__]\\_q\\1\\s[14]위험도와 변경 내역을 확인해 주세요!\\e",
                assess.level.label(lang),
                assess.trust_score,
                esc(&assess.scope_badge),
                m.completed_count(),
                m.steps.len(),
                preview_line,
            ),
            UiLang::Ja => format!(
                "\\_q\\0\\s[20]⛑ [{} · {} | {}] ({}/{})\\n{}\\q[✓ 許可,__agent_approve_once__]\\q[✓ 常に許可,__agent_approve_always__]\\q[× 却下,__agent_reject__]\\q[🖍 黒板を開く,__agent_open_board__]\\_q\\1\\s[14]リスクと変更プレビューを確認してね！\\e",
                assess.level.label(lang),
                assess.trust_score,
                esc(&assess.scope_badge),
                m.completed_count(),
                m.steps.len(),
                preview_line,
            ),
            UiLang::En => format!(
                "\\_q\\0\\s[20]⛑ [{} · {} | {}] ({}/{})\\n{}\\q[✓ Allow,__agent_approve_once__]\\q[✓ Always Allow,__agent_approve_always__]\\q[× Reject,__agent_reject__]\\q[🖍 Open Chalkboard,__agent_open_board__]\\_q\\1\\s[14]Check the risk badge and diff preview first!\\e",
                assess.level.label(lang),
                assess.trust_score,
                esc(&assess.scope_badge),
                m.completed_count(),
                m.steps.len(),
                preview_line,
            ),
        };
    }

    let first_summary = m
        .summary_lines
        .first()
        .map(|s| esc(s))
        .unwrap_or_else(|| esc(&m.title));
    match m.status {
        MissionStatus::Completed => match lang {
            UiLang::Ko => format!(
                "\\_q\\0\\s[20]⛑ 비서 작업 완료! ({}/{})\\n{}\\q[🖍 칠판 보기,__agent_open_board__]\\_q\\1\\s[14]깔끔하게 정리 끝냈어요!\\e",
                m.completed_count(),
                m.steps.len(),
                first_summary
            ),
            UiLang::Ja => format!(
                "\\_q\\0\\s[20]⛑ 秘書タスク完了！（{}/{}）\\n{}\\q[🖍 黒板を見る,__agent_open_board__]\\_q\\1\\s[14]きれいに整理できたよ！\\e",
                m.completed_count(),
                m.steps.len(),
                first_summary
            ),
            UiLang::En => format!(
                "\\_q\\0\\s[20]⛑ Mission complete! ({}/{})\\n{}\\q[🖍 View Chalkboard,__agent_open_board__]\\_q\\1\\s[14]All neatly organized!\\e",
                m.completed_count(),
                m.steps.len(),
                first_summary
            ),
        },
        MissionStatus::Cancelled => match lang {
            UiLang::Ko => "\\0\\s[0]요청하신 작업을 중단했어요. 칠판에서 언제든 다시 시작할 수 있어요.\\e".to_string(),
            UiLang::Ja => "\\0\\s[0]タスクを中止しました。黒板からいつでも再開できます。\\e".to_string(),
            UiLang::En => "\\0\\s[0]Mission cancelled. You can start a new one anytime on the Chalkboard.\\e".to_string(),
        },
        _ => match lang {
            UiLang::Ko => format!(
                "\\_q\\0\\s[20]⛑ 「{}」 작업을 시작했어요! 자세한 진척은 칠판에 분필로 실시간 표시 중이에요.\\q[🖍 칠판 열기,__agent_open_board__]\\_q\\1\\s[14]열심히 정리해 볼게요!\\e",
                esc(&m.title)
            ),
            UiLang::Ja => format!(
                "\\_q\\0\\s[20]⛑ 「{}」を開始しました！詳しい進捗は黒板にチョークでリアルタイム表示中です。\\q[🖍 黒板を開く,__agent_open_board__]\\_q\\1\\s[14]しっかり整理するよ！\\e",
                esc(&m.title)
            ),
            UiLang::En => format!(
                "\\_q\\0\\s[20]⛑ Started '{}' — live progress is on the Chalkboard!\\q[🖍 Open Chalkboard,__agent_open_board__]\\_q\\1\\s[14]On it!\\e",
                esc(&m.title)
            ),
        },
    }
}

/// Interactive logical-coordinate hit map returned by `render_chalkboard_into`.
#[derive(Debug, Clone, Copy, Default)]
pub struct LogicalRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl LogicalRect {
    pub fn contains(self, lx: f64, ly: f64) -> bool {
        self.w > 0.0
            && self.h > 0.0
            && lx >= self.x as f64
            && lx <= (self.x + self.w) as f64
            && ly >= self.y as f64
            && ly <= (self.y + self.h) as f64
    }
}

#[derive(Debug, Clone, Default)]
pub struct ChalkboardHitMap {
    pub close: LogicalRect,
    pub md_copy: LogicalRect,
    pub security_toggle: LogicalRect,
    pub inbox_toggle: LogicalRect,
    pub plan_toggle: LogicalRect,
    pub budget_toggle: Option<LogicalRect>,
    pub budget_presets: Vec<(crate::agent_budget::BudgetPreset, LogicalRect)>,
    pub budget_revoke: Option<LogicalRect>,
    pub plan_step_toggles: Vec<(usize, LogicalRect)>,
    pub plan_execute: Option<LogicalRect>,
    pub plan_select_all: Option<LogicalRect>,
    pub plan_cancel: Option<LogicalRect>,
    pub inbox_filter_toggle: Option<LogicalRect>,
    pub inbox_mark_all_read: Option<LogicalRect>,
    pub inbox_mark_read: Vec<(u64, LogicalRect)>,
    pub inbox_toggle_pin: Vec<(u64, LogicalRect)>,
    pub clear_all_policies: Option<LogicalRect>,
    pub revoke_policies: Vec<(String, LogicalRect)>,
    pub hist_prev: Option<LogicalRect>,
    pub hist_next: Option<LogicalRect>,
    pub hist_live: Option<LogicalRect>,
    pub approve_once: Option<LogicalRect>,
    pub approve_always: Option<LogicalRect>,
    pub reject: Option<LogicalRect>,
    pub presets: [(SecretaryPreset, LogicalRect); 4],
    pub resize_grip: LogicalRect,
    pub header_drag_h: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChalkboardClickAction {
    Close,
    CopyMarkdown,
    ToggleSecurityView,
    ToggleInboxView,
    TogglePlanView,
    ToggleBudgetView,
    BudgetGrantPreset(crate::agent_budget::BudgetPreset),
    BudgetRevoke,
    PlanToggleStep(usize),
    PlanExecute,
    PlanSelectAll,
    PlanCancel,
    InboxToggleUnreadFilter,
    InboxMarkAllRead,
    InboxMarkRead(usize),
    InboxTogglePin(usize),
    ClearAllPolicies,
    RevokePolicy(usize),
    HistoryPrev,
    HistoryNext,
    HistoryLive,
    ApproveOnce,
    ApproveAlways,
    Reject,
    RunPreset(SecretaryPreset),
    ResizeGrip,
    HeaderDrag,
    None,
}

impl ChalkboardHitMap {
    pub fn hit_test(&self, lx: f64, ly: f64) -> ChalkboardClickAction {
        if self.close.contains(lx, ly) {
            return ChalkboardClickAction::Close;
        }
        if self.md_copy.contains(lx, ly) {
            return ChalkboardClickAction::CopyMarkdown;
        }
        if self.security_toggle.contains(lx, ly) {
            return ChalkboardClickAction::ToggleSecurityView;
        }
        if self.inbox_toggle.contains(lx, ly) {
            return ChalkboardClickAction::ToggleInboxView;
        }
        if self.plan_toggle.contains(lx, ly) {
            return ChalkboardClickAction::TogglePlanView;
        }
        if let Some(r) = self.budget_toggle {
            if r.contains(lx, ly) {
                return ChalkboardClickAction::ToggleBudgetView;
            }
        }
        if let Some(r) = self.budget_revoke {
            if r.contains(lx, ly) {
                return ChalkboardClickAction::BudgetRevoke;
            }
        }
        for (preset, r) in &self.budget_presets {
            if r.contains(lx, ly) {
                return ChalkboardClickAction::BudgetGrantPreset(*preset);
            }
        }
        if let Some(r) = self.plan_execute {
            if r.contains(lx, ly) {
                return ChalkboardClickAction::PlanExecute;
            }
        }
        if let Some(r) = self.plan_select_all {
            if r.contains(lx, ly) {
                return ChalkboardClickAction::PlanSelectAll;
            }
        }
        if let Some(r) = self.plan_cancel {
            if r.contains(lx, ly) {
                return ChalkboardClickAction::PlanCancel;
            }
        }
        for (idx, (_, r)) in self.plan_step_toggles.iter().enumerate() {
            if r.contains(lx, ly) {
                return ChalkboardClickAction::PlanToggleStep(idx);
            }
        }
        if let Some(r) = self.inbox_filter_toggle {
            if r.contains(lx, ly) {
                return ChalkboardClickAction::InboxToggleUnreadFilter;
            }
        }
        if let Some(r) = self.inbox_mark_all_read {
            if r.contains(lx, ly) {
                return ChalkboardClickAction::InboxMarkAllRead;
            }
        }
        for (idx, (_, r)) in self.inbox_mark_read.iter().enumerate() {
            if r.contains(lx, ly) {
                return ChalkboardClickAction::InboxMarkRead(idx);
            }
        }
        for (idx, (_, r)) in self.inbox_toggle_pin.iter().enumerate() {
            if r.contains(lx, ly) {
                return ChalkboardClickAction::InboxTogglePin(idx);
            }
        }
        if let Some(r) = self.clear_all_policies {
            if r.contains(lx, ly) {
                return ChalkboardClickAction::ClearAllPolicies;
            }
        }
        for (idx, (_, r)) in self.revoke_policies.iter().enumerate() {
            if r.contains(lx, ly) {
                return ChalkboardClickAction::RevokePolicy(idx);
            }
        }
        if let Some(r) = self.hist_prev {
            if r.contains(lx, ly) {
                return ChalkboardClickAction::HistoryPrev;
            }
        }
        if let Some(r) = self.hist_next {
            if r.contains(lx, ly) {
                return ChalkboardClickAction::HistoryNext;
            }
        }
        if let Some(r) = self.hist_live {
            if r.contains(lx, ly) {
                return ChalkboardClickAction::HistoryLive;
            }
        }
        if let Some(r) = self.approve_once {
            if r.contains(lx, ly) {
                return ChalkboardClickAction::ApproveOnce;
            }
        }
        if let Some(r) = self.approve_always {
            if r.contains(lx, ly) {
                return ChalkboardClickAction::ApproveAlways;
            }
        }
        if let Some(r) = self.reject {
            if r.contains(lx, ly) {
                return ChalkboardClickAction::Reject;
            }
        }
        for (preset, rect) in &self.presets {
            if rect.contains(lx, ly) {
                return ChalkboardClickAction::RunPreset(*preset);
            }
        }
        if self.resize_grip.contains(lx, ly) {
            return ChalkboardClickAction::ResizeGrip;
        }
        if ly <= self.header_drag_h as f64 {
            return ChalkboardClickAction::HeaderDrag;
        }
        ChalkboardClickAction::None
    }
}

/// Render a handcrafted wooden-framed dark-green classroom Chalkboard directly into `canvas`
/// (reusing existing pixel buffer via `reset_transparent` for zero extra heap churn).
#[allow(clippy::too_many_arguments)]
pub fn render_chalkboard_into(
    canvas: &mut RgbaBitmap,
    snap: &AgentBoardSnapshot,
    text_renderer: &mut TextRenderer,
    logical_w: u32,
    logical_h: u32,
    scale: f32,
    lang: UiLang,
    md_copied: bool,
) -> ChalkboardHitMap {
    let (lw_u, lh_u) = clamp_chalkboard_size(logical_w, logical_h);
    let lw = lw_u as f32;
    let lh = lh_u as f32;
    let s = scale.clamp(1.0, 3.0);
    let sc = |v: f32| -> i32 { (v * s).round() as i32 };
    let w = (lw * s).round() as u32;
    let h = (lh * s).round() as u32;
    canvas.reset_transparent(w, h);

    let frame_t = 16.0f32;
    let tray_h = 22.0f32;
    let board_x = frame_t;
    let board_y = frame_t;
    let board_w = lw - frame_t * 2.0;
    let board_h = lh - frame_t * 2.0 - tray_h + 4.0;

    // 1. Soft outer drop shadow (skip opaque inner frame box overwritten in Step 2: ~92% fewer blends)
    let excl_frame = (
        sc(4.0 + 11.0),
        sc(4.0 + 11.0),
        sc(lw - 4.0 - 11.0),
        sc(lh - 8.0 - 11.0),
    );
    for i in (1..=5).rev() {
        let pad = i as f32 * 2.0;
        let alpha = (20 - i * 3).max(3) as u8;
        fill_rounded_rect_excluding(
            &mut canvas.data,
            w,
            h,
            sc(4.0 - pad * 0.35),
            sc(6.0 - pad * 0.2),
            sc((lw - 8.0) + pad * 0.7),
            sc((lh - 10.0) + pad * 0.7),
            sc(14.0),
            [18, 14, 10, alpha],
            excl_frame,
        );
    }

    // 2. Warm oak wooden outer frame + inner highlight bevel (skip slate interior overwritten in Step 3)
    let excl_board = (
        sc(board_x + 4.0),
        sc(board_y + 4.0),
        sc(board_x + board_w - 4.0),
        sc(board_y + board_h - 4.0),
    );
    fill_rounded_rect_excluding(
        &mut canvas.data,
        w,
        h,
        sc(4.0),
        sc(4.0),
        sc(lw - 8.0),
        sc(lh - 12.0),
        sc(11.0),
        [106, 68, 40, 255],
        excl_board,
    );
    fill_rounded_rect_excluding(
        &mut canvas.data,
        w,
        h,
        sc(7.0),
        sc(7.0),
        sc(lw - 14.0),
        sc(lh - 18.0),
        sc(9.0),
        [146, 98, 58, 255],
        excl_board,
    );
    fill_rect(
        &mut canvas.data,
        w,
        h,
        sc(12.0),
        sc(9.0),
        sc(lw - 24.0),
        sc(2.5).max(1),
        [182, 130, 82, 145],
    );

    // 3. Dark slate-green chalkboard interior with zero-alloc fixed-point vignette
    fill_rounded_rect_excluding(
        &mut canvas.data,
        w,
        h,
        sc(board_x - 2.0),
        sc(board_y - 2.0),
        sc(board_w + 4.0),
        sc(board_h + 4.0),
        sc(6.0),
        [16, 36, 27, 255],
        excl_board,
    );
    let bx0 = sc(board_x).max(0) as u32;
    let by0 = sc(board_y).max(0) as u32;
    let bx1 = sc(board_x + board_w).min(w as i32) as u32;
    let by1 = sc(board_y + board_h).min(h as i32) as u32;
    let bh_span = (by1.saturating_sub(by0)).max(1) as f32;
    let bw_span = (bx1.saturating_sub(bx0)).max(1) as i32;
    let half_bw = (bw_span / 2).max(1);
    let row_stride = (w as usize) * 4;
    for py in by0..by1 {
        let ty = (py - by0) as f32 / bh_span;
        let base_r = (29.0 - ty * 8.0) as i32;
        let base_g = (62.0 - ty * 15.0) as i32;
        let base_b = (47.0 - ty * 12.0) as i32;
        let cy_glow_fp = ((1.0 - (ty - 0.44).abs() * 1.1) * 2048.0) as i32;
        let py_hash = py.wrapping_mul(668265263);
        let row_start = (py as usize) * row_stride + (bx0 as usize) * 4;
        let row_end = (py as usize) * row_stride + (bx1 as usize) * 4;
        if row_end > canvas.data.len() {
            break;
        }
        for (off, pix) in canvas.data[row_start..row_end].chunks_exact_mut(4).enumerate() {
            let px = bx0 + off as u32;
            let dx = (off as i32 - half_bw).abs();
            let cx_term = (dx * 1331) / half_bw;
            let glow = ((cy_glow_fp - cx_term).max(0) * 8) >> 11;
            let dust = if (((px.wrapping_mul(374761393) ^ py_hash) >> 24) & 0x07) == 0 {
                4
            } else {
                0
            };
            let add = glow + dust;
            pix[0] = (base_r + add).clamp(14, 52) as u8;
            pix[1] = (base_g + add).clamp(32, 86) as u8;
            pix[2] = (base_b + add).clamp(24, 68) as u8;
            pix[3] = 255;
        }
    }

    // 4. Header controls: Close [×] + Copy [📋 MD] + Sentinel [🛡 N] + Inbox [📥 N] + Plan [📝]
    let close_rect = LogicalRect {
        x: board_x + board_w - 32.0,
        y: board_y + 10.0,
        w: 24.0,
        h: 24.0,
    };
    let md_rect = LogicalRect {
        x: close_rect.x - 52.0,
        y: board_y + 10.0,
        w: 48.0,
        h: 24.0,
    };
    let sec_w = if snap.security_view || snap.budget_view || snap.budget.active {
        52.0
    } else {
        44.0
    };
    let sec_rect = LogicalRect {
        x: md_rect.x - 4.0 - sec_w,
        y: board_y + 10.0,
        w: sec_w,
        h: 24.0,
    };
    let inbox_w = if snap.inbox_view { 52.0 } else { 44.0 };
    let inbox_rect = LogicalRect {
        x: sec_rect.x - 4.0 - inbox_w,
        y: board_y + 10.0,
        w: inbox_w,
        h: 24.0,
    };
    let plan_w = if snap.plan_view {
        54.0
    } else if snap.preflight_plan.is_some() {
        50.0
    } else {
        44.0
    };
    let plan_rect = LogicalRect {
        x: inbox_rect.x - 4.0 - plan_w,
        y: board_y + 10.0,
        w: plan_w,
        h: 24.0,
    };
    fill_rounded_rect(
        &mut canvas.data,
        w,
        h,
        sc(close_rect.x),
        sc(close_rect.y),
        sc(close_rect.w),
        sc(close_rect.h),
        sc(5.0),
        [52, 92, 74, 210],
    );
    draw_chalk_text(
        canvas,
        text_renderer,
        "×",
        sc(close_rect.x + 6.5),
        sc(close_rect.y + 1.5),
        20.0 * s,
        16.0 * s,
        [246, 250, 245, 255],
    );

    fill_rounded_rect(
        &mut canvas.data,
        w,
        h,
        sc(md_rect.x),
        sc(md_rect.y),
        sc(md_rect.w),
        sc(md_rect.h),
        sc(5.0),
        if md_copied {
            [44, 128, 86, 235]
        } else {
            [46, 86, 68, 220]
        },
    );
    draw_chalk_text(
        canvas,
        text_renderer,
        if md_copied { "✓ OK" } else { "📋 MD" },
        sc(md_rect.x + 5.0),
        sc(md_rect.y + 4.5),
        (md_rect.w - 6.0) * s,
        11.0 * s,
        [244, 250, 240, 255],
    );

    let sec_bg = if snap.security_view || snap.budget_view {
        [52, 116, 148, 240]
    } else if snap.budget.active {
        [32, 134, 116, 240]
    } else if !snap.always_allowed.is_empty() {
        [136, 92, 42, 235]
    } else {
        [44, 84, 66, 220]
    };
    let sec_lbl = if snap.security_view || snap.budget_view {
        match lang {
            UiLang::Ko => "← 작업".to_string(),
            UiLang::Ja => "← 作業".to_string(),
            UiLang::En => "← Work".to_string(),
        }
    } else if snap.budget.active {
        format!("⏱{}/{}", snap.budget.remaining_ops, snap.budget.max_ops)
    } else {
        format!("🛡 {}", snap.always_allowed.len())
    };
    fill_rounded_rect(
        &mut canvas.data,
        w,
        h,
        sc(sec_rect.x),
        sc(sec_rect.y),
        sc(sec_rect.w),
        sc(sec_rect.h),
        sc(5.0),
        sec_bg,
    );
    draw_chalk_text(
        canvas,
        text_renderer,
        &sec_lbl,
        sc(sec_rect.x + 5.0),
        sc(sec_rect.y + 4.5),
        (sec_rect.w - 6.0) * s,
        11.0 * s,
        [252, 248, 236, 255],
    );

    let inbox_bg = if snap.inbox_view {
        [52, 116, 148, 240]
    } else if snap.inbox_unread_count > 0 {
        [172, 92, 42, 240]
    } else {
        [44, 84, 66, 220]
    };
    let inbox_lbl = if snap.inbox_view {
        match lang {
            UiLang::Ko => "← 작업".to_string(),
            UiLang::Ja => "← 作業".to_string(),
            UiLang::En => "← Work".to_string(),
        }
    } else {
        format!("📥 {}", snap.inbox_unread_count)
    };
    fill_rounded_rect(
        &mut canvas.data,
        w,
        h,
        sc(inbox_rect.x),
        sc(inbox_rect.y),
        sc(inbox_rect.w),
        sc(inbox_rect.h),
        sc(5.0),
        inbox_bg,
    );
    draw_chalk_text(
        canvas,
        text_renderer,
        &inbox_lbl,
        sc(inbox_rect.x + 5.0),
        sc(inbox_rect.y + 4.5),
        (inbox_rect.w - 6.0) * s,
        11.0 * s,
        [255, 248, 236, 255],
    );

    let plan_bg = if snap.plan_view {
        [52, 116, 148, 240]
    } else if snap.preflight_plan.is_some() {
        [66, 126, 86, 240]
    } else {
        [44, 84, 66, 220]
    };
    let plan_lbl = if snap.plan_view {
        match lang {
            UiLang::Ko => "← 작업".to_string(),
            UiLang::Ja => "← 作業".to_string(),
            UiLang::En => "← Work".to_string(),
        }
    } else if let Some(ref p) = snap.preflight_plan {
        format!("📝{}/{}", p.enabled_count(), p.total_count())
    } else {
        match lang {
            UiLang::Ko => "📝플랜".to_string(),
            UiLang::Ja => "📝計画".to_string(),
            UiLang::En => "📝Plan".to_string(),
        }
    };
    fill_rounded_rect(
        &mut canvas.data,
        w,
        h,
        sc(plan_rect.x),
        sc(plan_rect.y),
        sc(plan_rect.w),
        sc(plan_rect.h),
        sc(5.0),
        plan_bg,
    );
    draw_chalk_text(
        canvas,
        text_renderer,
        &plan_lbl,
        sc(plan_rect.x + 4.0),
        sc(plan_rect.y + 4.5),
        (plan_rect.w - 5.0) * s,
        10.5 * s,
        [255, 250, 236, 255],
    );

    // 4.5. Header Mission History Pager ([◀] pos/N [▶]) when archived missions exist and not in sub-views
    let mut hist_prev_rect: Option<LogicalRect> = None;
    let mut hist_next_rect: Option<LogicalRect> = None;
    let mut hist_live_rect: Option<LogicalRect> = None;
    let controls_left_x = if !snap.security_view
        && !snap.budget_view
        && !snap.inbox_view
        && !snap.plan_view
        && snap.history_total > 0
    {
        let btn_w = 18.0;
        let mid_w = 32.0;
        let gap = 2.0;
        let next_r = LogicalRect {
            x: plan_rect.x - 4.0 - btn_w,
            y: board_y + 10.0,
            w: btn_w,
            h: 24.0,
        };
        let mid_r = LogicalRect {
            x: next_r.x - gap - mid_w,
            y: board_y + 10.0,
            w: mid_w,
            h: 24.0,
        };
        let prev_r = LogicalRect {
            x: mid_r.x - gap - btn_w,
            y: board_y + 10.0,
            w: btn_w,
            h: 24.0,
        };
        hist_prev_rect = Some(prev_r);
        hist_next_rect = Some(next_r);
        if snap.viewing_history {
            hist_live_rect = Some(mid_r);
        }
        let pager_bg = if snap.viewing_history {
            [42, 86, 108, 225]
        } else {
            [42, 76, 60, 210]
        };
        fill_rounded_rect(
            &mut canvas.data,
            w,
            h,
            sc(prev_r.x),
            sc(prev_r.y),
            sc(prev_r.w),
            sc(prev_r.h),
            sc(5.0),
            pager_bg,
        );
        draw_chalk_text(
            canvas,
            text_renderer,
            "◀",
            sc(prev_r.x + 4.0),
            sc(prev_r.y + 4.5),
            16.0 * s,
            10.5 * s,
            [240, 248, 242, 255],
        );
        fill_rounded_rect(
            &mut canvas.data,
            w,
            h,
            sc(mid_r.x),
            sc(mid_r.y),
            sc(mid_r.w),
            sc(mid_r.h),
            sc(5.0),
            if snap.viewing_history {
                [36, 72, 92, 220]
            } else {
                [30, 58, 45, 200]
            },
        );
        let pos_lbl = if snap.history_pos == 0 {
            format!("L/{}", snap.history_total)
        } else {
            format!("{}/{}", snap.history_pos, snap.history_total)
        };
        draw_chalk_text(
            canvas,
            text_renderer,
            &pos_lbl,
            sc(mid_r.x + 4.0),
            sc(mid_r.y + 4.5),
            (mid_r.w - 6.0) * s,
            10.5 * s,
            if snap.viewing_history {
                [168, 232, 255, 255]
            } else {
                [230, 242, 232, 245]
            },
        );
        fill_rounded_rect(
            &mut canvas.data,
            w,
            h,
            sc(next_r.x),
            sc(next_r.y),
            sc(next_r.w),
            sc(next_r.h),
            sc(5.0),
            pager_bg,
        );
        draw_chalk_text(
            canvas,
            text_renderer,
            "▶",
            sc(next_r.x + 5.0),
            sc(next_r.y + 4.5),
            16.0 * s,
            10.5 * s,
            [240, 248, 242, 255],
        );
        prev_r.x
    } else {
        plan_rect.x
    };

    // 5. Chalkboard Header Title & Mission Status Pill
    let inner_x = board_x + 18.0;
    let inner_w = board_w - 36.0;
    let header_title = if snap.plan_view {
        match lang {
            UiLang::Ko => "📝 위임 플랜 프리플라이트 편집기",
            UiLang::Ja => "📝 委任プラン プリフライト編集",
            UiLang::En => "📝 Preflight Plan Editor",
        }
    } else if snap.inbox_view {
        match lang {
            UiLang::Ko => "📥 위임 알림 통합 인박스",
            UiLang::Ja => "📥 委任通知インボックス",
            UiLang::En => "📥 Delegation Inbox",
        }
    } else if snap.budget_view {
        match lang {
            UiLang::Ko => "⏱ Sentinel 자율성 버짓",
            UiLang::Ja => "⏱ Sentinel 自律性バジェット",
            UiLang::En => "⏱ Sentinel Autonomy Budget",
        }
    } else if snap.security_view {
        match lang {
            UiLang::Ko => "🛡 Sentinel 보안 정책 · 감사 로그",
            UiLang::Ja => "🛡 Sentinel セキュリティ方針・監査",
            UiLang::En => "🛡 Sentinel Policy & Audit",
        }
    } else {
        match lang {
            UiLang::Ko => "🖍 AI 비서 작업 칠판",
            UiLang::Ja => "🖍 AI秘書 作業黒板",
            UiLang::En => "🖍 AI Secretary Chalkboard",
        }
    };
    let mission = &snap.mission;
    let status_txt = if snap.plan_view {
        if let Some(ref p) = snap.preflight_plan {
            match lang {
                UiLang::Ko => format!("[선택 {}/{}]", p.enabled_count(), p.total_count()),
                UiLang::Ja => format!("[選択 {}/{}]", p.enabled_count(), p.total_count()),
                UiLang::En => format!("[Plan {}/{}]", p.enabled_count(), p.total_count()),
            }
        } else {
            match lang {
                UiLang::Ko => "[대기]".to_string(),
                UiLang::Ja => "[待機]".to_string(),
                UiLang::En => "[Ready]".to_string(),
            }
        }
    } else if snap.inbox_view {
        match lang {
            UiLang::Ko => format!("[미확인 {}건]", snap.inbox_unread_count),
            UiLang::Ja => format!("[未確認 {}件]", snap.inbox_unread_count),
            UiLang::En => format!("[Unread: {}]", snap.inbox_unread_count),
        }
    } else if snap.budget_view {
        if snap.budget.active {
            match lang {
                UiLang::Ko => format!("[활성 {}/{}]", snap.budget.remaining_ops, snap.budget.max_ops),
                UiLang::Ja => format!("[有効 {}/{}]", snap.budget.remaining_ops, snap.budget.max_ops),
                UiLang::En => format!("[ON {}/{}]", snap.budget.remaining_ops, snap.budget.max_ops),
            }
        } else {
            match lang {
                UiLang::Ko => "[OFF·잠금]".to_string(),
                UiLang::Ja => "[OFF·保護]".to_string(),
                UiLang::En => "[OFF·Safe]".to_string(),
            }
        }
    } else if snap.security_view {
        match lang {
            UiLang::Ko => format!("[상시허가 {}건]", snap.always_allowed.len()),
            UiLang::Ja => format!("[常時許可 {}件]", snap.always_allowed.len()),
            UiLang::En => format!("[Rules: {}]", snap.always_allowed.len()),
        }
    } else if snap.viewing_history {
        match lang {
            UiLang::Ko => format!("[이력·{}]", mission.status.label(lang)),
            UiLang::Ja => format!("[履歴·{}]", mission.status.label(lang)),
            UiLang::En => format!("[HIST·{}]", mission.status.label(lang)),
        }
    } else {
        format!("[{}]", mission.status.label(lang))
    };
    let status_col = if snap.plan_view {
        if snap
            .preflight_plan
            .as_ref()
            .is_some_and(|p| p.enabled_count() == 0)
        {
            [255, 162, 152, 255]
        } else {
            [168, 246, 198, 255]
        }
    } else if snap.inbox_view {
        if snap.inbox_pending_count > 0 {
            [255, 198, 128, 255]
        } else if snap.inbox_unread_count > 0 {
            [164, 232, 255, 255]
        } else {
            [152, 242, 186, 255]
        }
    } else if snap.budget_view {
        if snap.budget.active {
            [136, 246, 212, 255]
        } else {
            [212, 232, 222, 245]
        }
    } else if snap.security_view {
        if snap.always_allowed.is_empty() {
            [152, 242, 186, 255]
        } else {
            [255, 206, 128, 255]
        }
    } else if snap.viewing_history {
        [158, 226, 255, 255]
    } else {
        match mission.status {
            MissionStatus::WaitingApproval => [255, 178, 134, 255],
            MissionStatus::Completed => [152, 242, 186, 255],
            MissionStatus::Running => [255, 236, 146, 255],
            MissionStatus::Failed => [255, 142, 142, 255],
            _ => [212, 228, 220, 240],
        }
    };

    let status_w = if snap.security_view
        || snap.budget_view
        || snap.inbox_view
        || snap.plan_view
        || snap.viewing_history
    {
        86.0
    } else {
        76.0
    };
    let status_x = (controls_left_x - status_w - 4.0).max(inner_x + 128.0);
    let title_w = (status_x - inner_x - 4.0).max(110.0);
    draw_chalk_text(
        canvas,
        text_renderer,
        header_title,
        sc(inner_x),
        sc(board_y + 11.0),
        title_w * s,
        14.5 * s,
        [255, 238, 156, 255],
    );
    if status_x + status_w <= controls_left_x - 2.0 {
        draw_chalk_text(
            canvas,
            text_renderer,
            &status_txt,
            sc(status_x),
            sc(board_y + 13.0),
            status_w * s,
            11.0 * s,
            status_col,
        );
    }

    // Chalk hand-drawn dashed divider line under header
    draw_chalk_dashed_line(
        &mut canvas.data,
        w,
        h,
        sc(inner_x),
        sc(board_y + 42.0),
        sc(inner_w),
        sc(2.0).max(1),
        [224, 238, 228, 135],
    );

    let presets_y = board_y + board_h - 42.0;
    let mut hit = ChalkboardHitMap {
        close: close_rect,
        md_copy: md_rect,
        security_toggle: sec_rect,
        inbox_toggle: inbox_rect,
        plan_toggle: plan_rect,
        budget_toggle: None,
        budget_presets: Vec::new(),
        budget_revoke: None,
        plan_step_toggles: Vec::new(),
        plan_execute: None,
        plan_select_all: None,
        plan_cancel: None,
        inbox_filter_toggle: None,
        inbox_mark_all_read: None,
        inbox_mark_read: Vec::new(),
        inbox_toggle_pin: Vec::new(),
        clear_all_policies: None,
        revoke_policies: Vec::new(),
        hist_prev: hist_prev_rect,
        hist_next: hist_next_rect,
        hist_live: hist_live_rect,
        approve_once: None,
        approve_always: None,
        reject: None,
        presets: [
            (SecretaryPreset::MorningPrep, LogicalRect::default()),
            (SecretaryPreset::ClipboardTriage, LogicalRect::default()),
            (SecretaryPreset::KnowledgeAudit, LogicalRect::default()),
            (SecretaryPreset::DailyWrapup, LogicalRect::default()),
        ],
        resize_grip: LogicalRect {
            x: lw - 34.0,
            y: lh - 34.0,
            w: 28.0,
            h: 28.0,
        },
        header_drag_h: board_y + 42.0,
    };

    if snap.plan_view {
        // === SPEC-AGT-09: Inline Multi-Step Preflight Plan Editor & Per-Step Checklist ===
        let plan_hdr_y = board_y + 50.0;
        let action_bar_y = presets_y - 36.0;
        if let Some(ref plan) = snap.preflight_plan {
            let highest_risk = plan.highest_enabled_risk();
            let (risk_bg, risk_fg) = highest_risk.pill_colors();
            let risk_pill_w = 88.0;
            let risk_pill_r = LogicalRect {
                x: inner_x + inner_w - risk_pill_w,
                y: plan_hdr_y - 1.0,
                w: risk_pill_w,
                h: 22.0,
            };
            fill_rounded_rect(
                &mut canvas.data,
                w,
                h,
                sc(risk_pill_r.x),
                sc(risk_pill_r.y),
                sc(risk_pill_r.w),
                sc(risk_pill_r.h),
                sc(5.0),
                risk_bg,
            );
            draw_chalk_text(
                canvas,
                text_renderer,
                highest_risk.label(lang),
                sc(risk_pill_r.x + 6.0),
                sc(risk_pill_r.y + 3.5),
                (risk_pill_r.w - 10.0) * s,
                10.2 * s,
                risk_fg,
            );

            let plan_hdr_txt = match lang {
                UiLang::Ko => format!(
                    "▸ {}  (선택 {}/{} · 건너뜀 {})",
                    truncate_chars(&plan.title, 26),
                    plan.enabled_count(),
                    plan.total_count(),
                    plan.skipped_count()
                ),
                UiLang::Ja => format!(
                    "▸ {}  (選択 {}/{}・スキップ {})",
                    truncate_chars(&plan.title, 24),
                    plan.enabled_count(),
                    plan.total_count(),
                    plan.skipped_count()
                ),
                UiLang::En => format!(
                    "▸ {}  ({}/{} on · {} skip)",
                    truncate_chars(&plan.title, 26),
                    plan.enabled_count(),
                    plan.total_count(),
                    plan.skipped_count()
                ),
            };
            draw_chalk_text(
                canvas,
                text_renderer,
                &plan_hdr_txt,
                sc(inner_x),
                sc(plan_hdr_y + 1.0),
                (risk_pill_r.x - inner_x - 8.0).max(120.0) * s,
                12.2 * s,
                [255, 232, 152, 255],
            );

            let hint_txt = match lang {
                UiLang::Ko => "각 단계를 클릭해 [✓] 포함 / [-] 건너뛰기를 토글하고 아래 프리셋 칩으로 다른 플랜을 불러올 수 있습니다.",
                UiLang::Ja => "各ステップをクリックして [✓] 実行 / [-] スキップを切替、下段プリセットで別プランへ変更できます。",
                UiLang::En => "Click any step row to toggle [✓] Include / [-] Skip, or pick a preset chip below to stage another plan.",
            };
            draw_chalk_text(
                canvas,
                text_renderer,
                hint_txt,
                sc(inner_x),
                sc(plan_hdr_y + 22.0),
                inner_w * s,
                10.2 * s,
                [188, 224, 206, 230],
            );

            let list_y = plan_hdr_y + 42.0;
            let avail_h = (action_bar_y - 8.0 - list_y).max(60.0);
            let max_visible = (avail_h / 34.0).floor().clamp(1.0, 6.0) as usize;
            let vis_count = plan.steps.len().min(max_visible).max(1);
            let row_h = (avail_h / vis_count as f32).clamp(34.0, 48.0);

            for (idx, step) in plan.steps.iter().take(max_visible).enumerate() {
                let ry = list_y + idx as f32 * row_h;
                let row_rect = LogicalRect {
                    x: inner_x - 2.0,
                    y: ry,
                    w: inner_w + 4.0,
                    h: (row_h - 5.0).max(28.0),
                };
                let row_bg = if step.enabled {
                    if step.permission.requires_approval() {
                        [46, 62, 46, 232]
                    } else {
                        [32, 66, 50, 228]
                    }
                } else {
                    [24, 44, 36, 185]
                };
                fill_rounded_rect(
                    &mut canvas.data,
                    w,
                    h,
                    sc(row_rect.x),
                    sc(row_rect.y),
                    sc(row_rect.w),
                    sc(row_rect.h),
                    sc(6.0),
                    row_bg,
                );
                hit.plan_step_toggles.push((step.id, row_rect));

                // Checkbox badge: [✓] or [-]
                let chk_w = 34.0;
                let chk_r = LogicalRect {
                    x: row_rect.x + 6.0,
                    y: row_rect.y + ((row_rect.h - 22.0) * 0.5).max(3.0),
                    w: chk_w,
                    h: 22.0,
                };
                fill_rounded_rect(
                    &mut canvas.data,
                    w,
                    h,
                    sc(chk_r.x),
                    sc(chk_r.y),
                    sc(chk_r.w),
                    sc(chk_r.h),
                    sc(4.0),
                    if step.enabled {
                        [44, 132, 82, 240]
                    } else {
                        [62, 74, 68, 210]
                    },
                );
                draw_chalk_text(
                    canvas,
                    text_renderer,
                    if step.enabled { "[✓]" } else { "[-]" },
                    sc(chk_r.x + 5.0),
                    sc(chk_r.y + 3.0),
                    (chk_r.w - 6.0) * s,
                    11.0 * s,
                    if step.enabled {
                        [242, 255, 246, 255]
                    } else {
                        [186, 200, 192, 225]
                    },
                );

                // Right-aligned permission + risk pill
                let (s_risk_bg, s_risk_fg) = if step.enabled {
                    step.risk_level.pill_colors()
                } else {
                    ([54, 66, 60, 195], [176, 190, 182, 215])
                };
                let perm_w = 96.0;
                let perm_r = LogicalRect {
                    x: row_rect.x + row_rect.w - perm_w - 6.0,
                    y: row_rect.y + ((row_rect.h - 20.0) * 0.5).max(4.0),
                    w: perm_w,
                    h: 20.0,
                };
                fill_rounded_rect(
                    &mut canvas.data,
                    w,
                    h,
                    sc(perm_r.x),
                    sc(perm_r.y),
                    sc(perm_r.w),
                    sc(perm_r.h),
                    sc(4.0),
                    s_risk_bg,
                );
                let perm_lbl = if step.enabled {
                    format!("{}·{}", step.permission.badge(lang), step.risk_level.short_code())
                } else {
                    match lang {
                        UiLang::Ko => "건너뜀·SKIP".to_string(),
                        UiLang::Ja => "スキップ".to_string(),
                        UiLang::En => "SKIPPED".to_string(),
                    }
                };
                draw_chalk_text(
                    canvas,
                    text_renderer,
                    &perm_lbl,
                    sc(perm_r.x + 5.0),
                    sc(perm_r.y + 3.0),
                    (perm_r.w - 8.0) * s,
                    9.8 * s,
                    s_risk_fg,
                );

                // Step title & optional detail
                let text_x = chk_r.x + chk_r.w + 8.0;
                let text_w = (perm_r.x - text_x - 8.0).max(110.0);
                let custom_tag = if step.custom { "★ " } else { "" };
                let title_line = format!("{custom_tag}{}. {}", step.id, step.title);
                draw_chalk_text(
                    canvas,
                    text_renderer,
                    &title_line,
                    sc(text_x),
                    sc(row_rect.y + if row_rect.h >= 38.0 { 4.5 } else { 7.5 }),
                    text_w * s,
                    11.5 * s,
                    if step.enabled {
                        [248, 252, 244, 255]
                    } else {
                        [168, 184, 176, 200]
                    },
                );
                if row_rect.h >= 38.0 && !step.detail.is_empty() {
                    draw_chalk_text(
                        canvas,
                        text_renderer,
                        &truncate_chars(&step.detail, 42),
                        sc(text_x),
                        sc(row_rect.y + 21.5),
                        text_w * s,
                        9.8 * s,
                        if step.enabled {
                            [184, 224, 204, 225]
                        } else {
                            [146, 162, 154, 175]
                        },
                    );
                }
            }

            // Bottom inline action bar: [▶ 선택 단계 실행 (N/M)] [↺ 전체 선택] [× 취소]
            let btn_h = 26.0;
            let gap = 8.0;
            let cancel_w = 76.0;
            let reset_w = 96.0;
            let exec_w = (inner_w - cancel_w - reset_w - gap * 2.0).max(160.0);
            let exec_r = LogicalRect {
                x: inner_x,
                y: action_bar_y,
                w: exec_w,
                h: btn_h,
            };
            let reset_r = LogicalRect {
                x: exec_r.x + exec_r.w + gap,
                y: action_bar_y,
                w: reset_w,
                h: btn_h,
            };
            let cancel_r = LogicalRect {
                x: reset_r.x + reset_r.w + gap,
                y: action_bar_y,
                w: cancel_w,
                h: btn_h,
            };
            let can_run = plan.enabled_count() > 0;
            hit.plan_execute = Some(exec_r);
            hit.plan_select_all = Some(reset_r);
            hit.plan_cancel = Some(cancel_r);
            let exec_lbl = if can_run {
                match lang {
                    UiLang::Ko => format!("▶ 선택 단계 실행 ({}/{})", plan.enabled_count(), plan.total_count()),
                    UiLang::Ja => format!("▶ 選択ステップ実行 ({}/{})", plan.enabled_count(), plan.total_count()),
                    UiLang::En => format!("▶ Run Selected ({}/{})", plan.enabled_count(), plan.total_count()),
                }
            } else {
                match lang {
                    UiLang::Ko => "▶ 1개 이상 선택 필요".to_string(),
                    UiLang::Ja => "▶ 1件以上選択が必要".to_string(),
                    UiLang::En => "▶ Select >= 1 step".to_string(),
                }
            };
            draw_chalk_button(
                canvas,
                text_renderer,
                exec_r,
                &exec_lbl,
                if can_run {
                    [44, 134, 82, 245]
                } else {
                    [72, 82, 76, 200]
                },
                [246, 255, 248, 255],
                s,
            );
            let reset_lbl = match lang {
                UiLang::Ko => "↺ 전체 선택",
                UiLang::Ja => "↺ 全て選択",
                UiLang::En => "↺ Select All",
            };
            draw_chalk_button(
                canvas,
                text_renderer,
                reset_r,
                reset_lbl,
                [56, 102, 128, 235],
                [240, 250, 255, 255],
                s,
            );
            let cancel_lbl = match lang {
                UiLang::Ko => "× 취소",
                UiLang::Ja => "× 取消",
                UiLang::En => "× Cancel",
            };
            draw_chalk_button(
                canvas,
                text_renderer,
                cancel_r,
                cancel_lbl,
                [132, 58, 56, 235],
                [255, 242, 242, 255],
                s,
            );
        } else {
            fill_rounded_rect(
                &mut canvas.data,
                w,
                h,
                sc(inner_x - 2.0),
                sc(plan_hdr_y + 10.0),
                sc(inner_w + 4.0),
                sc(54.0),
                sc(7.0),
                [28, 66, 48, 220],
            );
            let empty_msg = match lang {
                UiLang::Ko => "아래 프리셋 칩을 눌러 실행 전 단계별 [✓]/[-] 체크리스트를 열어보세요.",
                UiLang::Ja => "下のプリセットを押すと実行前ステップ選択チェックリストが開きます。",
                UiLang::En => "Click any preset chip below to stage an interactive preflight checklist.",
            };
            draw_chalk_text(
                canvas,
                text_renderer,
                empty_msg,
                sc(inner_x + 8.0),
                sc(plan_hdr_y + 24.0),
                (inner_w - 16.0) * s,
                11.8 * s,
                [196, 244, 212, 255],
            );
        }
    } else if snap.inbox_view {
        // === SPEC-AGT-08: Inline Delegation Notification Inbox & Unread Digest ===
        let inbox_hdr_y = board_y + 50.0;
        let pending_u = snap
            .inbox_items
            .iter()
            .filter(|i| !i.read && i.severity == crate::agent_inbox::InboxSeverity::PendingApproval)
            .count();
        let done_u = snap
            .inbox_items
            .iter()
            .filter(|i| !i.read && i.severity == crate::agent_inbox::InboxSeverity::Completed)
            .count();
        let err_u = snap
            .inbox_items
            .iter()
            .filter(|i| !i.read && i.severity == crate::agent_inbox::InboxSeverity::Error)
            .count();
        let summary_hdr = match lang {
            UiLang::Ko => format!(
                "📨 미확인 {} · 승인대기 {} · 완료 {} · 오류 {}",
                snap.inbox_unread_count, pending_u, done_u, err_u
            ),
            UiLang::Ja => format!(
                "📨 未確認 {}・承認待ち {}・完了 {}・エラー {}",
                snap.inbox_unread_count, pending_u, done_u, err_u
            ),
            UiLang::En => format!(
                "📨 Unread {} · Pending {} · Done {} · Errors {}",
                snap.inbox_unread_count, pending_u, done_u, err_u
            ),
        };

        let read_all_w = if snap.inbox_unread_count > 0 { 88.0 } else { 0.0 };
        let filter_w = 82.0;
        let mut right_cursor = inner_x + inner_w;
        if read_all_w > 0.0 {
            let r_all = LogicalRect {
                x: right_cursor - read_all_w,
                y: inbox_hdr_y - 1.0,
                w: read_all_w,
                h: 24.0,
            };
            hit.inbox_mark_all_read = Some(r_all);
            let lbl = match lang {
                UiLang::Ko => "✓ 모두 읽음",
                UiLang::Ja => "✓ 全て既読",
                UiLang::En => "✓ Read All",
            };
            draw_chalk_button(
                canvas,
                text_renderer,
                r_all,
                lbl,
                [46, 118, 78, 235],
                [244, 255, 246, 255],
                s,
            );
            right_cursor = r_all.x - 6.0;
        }
        let filter_r = LogicalRect {
            x: right_cursor - filter_w,
            y: inbox_hdr_y - 1.0,
            w: filter_w,
            h: 24.0,
        };
        hit.inbox_filter_toggle = Some(filter_r);
        let filter_lbl = if snap.inbox_unread_only {
            match lang {
                UiLang::Ko => "● 미확인만",
                UiLang::Ja => "● 未確認",
                UiLang::En => "● Unread",
            }
        } else {
            match lang {
                UiLang::Ko => "📋 전체보기",
                UiLang::Ja => "📋 全表示",
                UiLang::En => "📋 Show All",
            }
        };
        draw_chalk_button(
            canvas,
            text_renderer,
            filter_r,
            filter_lbl,
            if snap.inbox_unread_only {
                [146, 94, 42, 235]
            } else {
                [46, 86, 68, 225]
            },
            [250, 248, 238, 255],
            s,
        );
        draw_chalk_text(
            canvas,
            text_renderer,
            &summary_hdr,
            sc(inner_x),
            sc(inbox_hdr_y + 2.0),
            (filter_r.x - inner_x - 8.0).max(120.0) * s,
            12.2 * s,
            [255, 226, 146, 255],
        );

        let list_y = inbox_hdr_y + 30.0;
        let row_h = 54.0;
        let max_rows = (((presets_y - 10.0 - list_y) / row_h).floor() as usize).clamp(1, 6);
        let visible_items: Vec<&crate::agent_inbox::InboxEntry> = snap
            .inbox_items
            .iter()
            .filter(|i| !snap.inbox_unread_only || !i.read)
            .take(max_rows)
            .collect();

        if visible_items.is_empty() {
            fill_rounded_rect(
                &mut canvas.data,
                w,
                h,
                sc(inner_x - 2.0),
                sc(list_y),
                sc(inner_w + 4.0),
                sc(54.0),
                sc(7.0),
                [28, 66, 48, 220],
            );
            let empty_msg = match lang {
                UiLang::Ko => "✓ 미확인 위임 알림이 없습니다. 예약 루틴·칠판 미션·폴더 정리·외부 MCP 결과가 이곳에 자동 모입니다.",
                UiLang::Ja => "✓ 未確認の委任通知はありません。予約ルーチン・黒板・整理・外部MCP結果が自動集約されます。",
                UiLang::En => "✓ Inbox clear! Routine, Chalkboard, Folder Organizer & MCP notifications appear here automatically.",
            };
            draw_chalk_text(
                canvas,
                text_renderer,
                empty_msg,
                sc(inner_x + 8.0),
                sc(list_y + 15.0),
                (inner_w - 16.0) * s,
                11.8 * s,
                [168, 244, 196, 255],
            );
        } else {
            for (idx, item) in visible_items.iter().enumerate() {
                let ry = list_y + idx as f32 * row_h;
                let card_bg = if !item.read {
                    [34, 66, 52, 225]
                } else {
                    [23, 49, 37, 195]
                };
                fill_rounded_rect(
                    &mut canvas.data,
                    w,
                    h,
                    sc(inner_x - 2.0),
                    sc(ry),
                    sc(inner_w + 4.0),
                    sc(row_h - 6.0),
                    sc(6.0),
                    card_bg,
                );

                // Severity color pill
                let (sev_bg, sev_fg) = match item.severity {
                    crate::agent_inbox::InboxSeverity::PendingApproval => {
                        ([176, 108, 38, 240], [255, 248, 232, 255])
                    }
                    crate::agent_inbox::InboxSeverity::Completed => {
                        ([44, 124, 78, 235], [240, 255, 244, 255])
                    }
                    crate::agent_inbox::InboxSeverity::Error => {
                        ([166, 58, 54, 240], [255, 242, 242, 255])
                    }
                    crate::agent_inbox::InboxSeverity::Info => {
                        ([48, 104, 138, 235], [238, 250, 255, 255])
                    }
                };
                let pill_w = 56.0;
                fill_rounded_rect(
                    &mut canvas.data,
                    w,
                    h,
                    sc(inner_x + 4.0),
                    sc(ry + 6.0),
                    sc(pill_w),
                    sc(19.0),
                    sc(4.0),
                    sev_bg,
                );
                draw_chalk_text(
                    canvas,
                    text_renderer,
                    item.severity.badge(lang),
                    sc(inner_x + 8.0),
                    sc(ry + 7.5),
                    (pill_w - 6.0) * s,
                    10.2 * s,
                    sev_fg,
                );

                // Right-side compact action buttons: [📌] + optional [✓]
                let pin_r = LogicalRect {
                    x: inner_x + inner_w - 30.0,
                    y: ry + 11.0,
                    w: 26.0,
                    h: 24.0,
                };
                draw_chalk_button(
                    canvas,
                    text_renderer,
                    pin_r,
                    "📌",
                    if item.pinned {
                        [152, 114, 42, 240]
                    } else {
                        [42, 74, 58, 215]
                    },
                    [255, 248, 232, 255],
                    s,
                );
                hit.inbox_toggle_pin.push((item.id, pin_r));

                let mut text_right = pin_r.x - 6.0;
                if !item.read {
                    let read_r = LogicalRect {
                        x: pin_r.x - 32.0,
                        y: ry + 11.0,
                        w: 26.0,
                        h: 24.0,
                    };
                    draw_chalk_button(
                        canvas,
                        text_renderer,
                        read_r,
                        "✓",
                        [48, 126, 82, 235],
                        [244, 255, 246, 255],
                        s,
                    );
                    hit.inbox_mark_read.push((item.id, read_r));
                    text_right = read_r.x - 6.0;
                }

                let text_x = inner_x + pill_w + 10.0;
                let text_w = (text_right - text_x).max(120.0);
                let dot = if item.read { "○" } else { "●" };
                let pin_mark = if item.pinned { "📌 " } else { "" };
                let line1 = format!(
                    "{dot} {pin_mark}[{}] {} ({})",
                    item.source.label(lang),
                    truncate_chars(&item.title, 22),
                    item.created_at
                );
                draw_chalk_text(
                    canvas,
                    text_renderer,
                    &line1,
                    sc(text_x),
                    sc(ry + 5.0),
                    text_w * s,
                    11.5 * s,
                    if item.read {
                        [206, 224, 214, 225]
                    } else {
                        [252, 252, 242, 255]
                    },
                );

                let hint_part = if item.action_hint.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", item.action_hint)
                };
                let line2 = format!(
                    "{}{}",
                    truncate_chars(&redact_agent_secrets(&item.summary), 38),
                    hint_part
                );
                draw_chalk_text(
                    canvas,
                    text_renderer,
                    &line2,
                    sc(text_x),
                    sc(ry + 25.0),
                    text_w * s,
                    10.6 * s,
                    [182, 224, 206, 235],
                );
            }
        }
    } else if snap.budget_view {
        // === SPEC-AGT-10: Sentinel Autonomy Budget & Scoped Session Trust Lease Console ===
        let top_y = board_y + 49.0;
        let b = &snap.budget;

        // Top row: Sub-view title + 1-click switch to Policy & Audit view
        let switch_w = 132.0;
        let switch_r = LogicalRect {
            x: inner_x + inner_w - switch_w,
            y: top_y - 1.0,
            w: switch_w,
            h: 23.0,
        };
        hit.budget_toggle = Some(switch_r);
        let switch_lbl = match lang {
            UiLang::Ko => "🔐 상시정책·감사 →",
            UiLang::Ja => "🔐 常時方針・監査 →",
            UiLang::En => "🔐 Policy & Audit →",
        };
        draw_chalk_button(
            canvas,
            text_renderer,
            switch_r,
            switch_lbl,
            [44, 88, 108, 235],
            [236, 248, 255, 255],
            s,
        );

        let sub_hdr = match lang {
            UiLang::Ko => "⏱ 일시 세션 신뢰 리스 (시간·횟수 만료 시 자동 Fail-Closed 복귀)",
            UiLang::Ja => "⏱ 一時セッション信頼リース（時間・回数満了で自動Fail-Closed復帰）",
            UiLang::En => "⏱ Scoped Session Trust Lease (Auto Fail-Closed on expiry)",
        };
        draw_chalk_text(
            canvas,
            text_renderer,
            sub_hdr,
            sc(inner_x),
            sc(top_y + 2.0),
            (inner_w - switch_w - 10.0).max(160.0) * s,
            11.4 * s,
            [176, 244, 224, 255],
        );

        // Hero Status Card (Active Lease vs OFF Fail-Closed)
        let card_y = top_y + 28.0;
        let card_h = 84.0;
        let (card_bg, border_col) = if b.active {
            ([24, 72, 64, 232], [116, 242, 204, 225])
        } else {
            ([28, 56, 46, 224], [176, 214, 194, 185])
        };
        fill_rounded_rect(
            &mut canvas.data,
            w,
            h,
            sc(inner_x - 2.0),
            sc(card_y),
            sc(inner_w + 4.0),
            sc(card_h),
            sc(8.0),
            card_bg,
        );
        draw_chalk_dashed_line(
            &mut canvas.data,
            w,
            h,
            sc(inner_x + 4.0),
            sc(card_y + 2.0),
            sc(inner_w - 8.0),
            sc(1.5).max(1),
            border_col,
        );

        if b.active {
            let scope_badge = b
                .max_risk
                .map(|r| r.badge(lang))
                .unwrap_or("LOW");
            let pill_w = 82.0;
            fill_rounded_rect(
                &mut canvas.data,
                w,
                h,
                sc(inner_x + 8.0),
                sc(card_y + 9.0),
                sc(pill_w),
                sc(20.0),
                sc(5.0),
                [36, 146, 114, 245],
            );
            draw_chalk_text(
                canvas,
                text_renderer,
                scope_badge,
                sc(inner_x + 14.0),
                sc(card_y + 11.5),
                (pill_w - 10.0) * s,
                10.5 * s,
                [242, 255, 250, 255],
            );

            // Red 1-Click Emergency Revoke button on the right
            let rev_w = 104.0;
            let rev_r = LogicalRect {
                x: inner_x + inner_w - rev_w - 6.0,
                y: card_y + 9.0,
                w: rev_w,
                h: 25.0,
            };
            hit.budget_revoke = Some(rev_r);
            let rev_lbl = match lang {
                UiLang::Ko => "× 즉시 철회",
                UiLang::Ja => "× 即時撤回",
                UiLang::En => "× Revoke Now",
            };
            draw_chalk_button(
                canvas,
                text_renderer,
                rev_r,
                rev_lbl,
                [168, 56, 56, 245],
                [255, 244, 244, 255],
                s,
            );

            let title_x = inner_x + pill_w + 16.0;
            let title_w = (rev_r.x - title_x - 8.0).max(120.0);
            let rem_time = b.remaining_time_compact(lang);
            let lease_line = match lang {
                UiLang::Ko => format!("남은 횟수 {}/{}회 · 잔여 {}", b.remaining_ops, b.max_ops, rem_time),
                UiLang::Ja => format!("残り {}/{}回 · 残時間 {}", b.remaining_ops, b.max_ops, rem_time),
                UiLang::En => format!("Left {}/{} ops · {}", b.remaining_ops, b.max_ops, rem_time),
            };
            draw_chalk_text(
                canvas,
                text_renderer,
                &lease_line,
                sc(title_x),
                sc(card_y + 11.0),
                title_w * s,
                12.2 * s,
                [248, 255, 250, 255],
            );

            // Quota progress bar
            let qbar_y = card_y + 39.0;
            let qbar_w = inner_w - 16.0;
            fill_rounded_rect(
                &mut canvas.data,
                w,
                h,
                sc(inner_x + 8.0),
                sc(qbar_y),
                sc(qbar_w),
                sc(9.0),
                sc(4.0),
                [18, 44, 38, 230],
            );
            let ratio = if b.max_ops > 0 {
                (b.remaining_ops as f32 / b.max_ops as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            if ratio > 0.0 {
                fill_rounded_rect(
                    &mut canvas.data,
                    w,
                    h,
                    sc(inner_x + 9.0),
                    sc(qbar_y + 1.0),
                    sc(((qbar_w - 2.0) * ratio).max(8.0)),
                    sc(7.0),
                    sc(3.5),
                    [110, 238, 194, 245],
                );
            }

            let cb_blocks = b
                .lease
                .as_ref()
                .map(|l| l.circuit_breaker_blocks)
                .unwrap_or(0);
            let exp_hhmm = b
                .lease
                .as_ref()
                .map(|l| l.expires_at_label.as_str())
                .unwrap_or("--:--");
            let meta_line = match lang {
                UiLang::Ko => format!(
                    "만료 시각 {} · 이번 세션 자동승인 {}건 · 고위험 차단 {}건 · 누적 자동승인 {}건",
                    exp_hhmm, b.used_ops, cb_blocks, b.total_auto_approved_lifetime
                ),
                UiLang::Ja => format!(
                    "満了 {} · 自動承認 {}件 · 高リスク遮断 {}件 · 累計自動承認 {}件",
                    exp_hhmm, b.used_ops, cb_blocks, b.total_auto_approved_lifetime
                ),
                UiLang::En => format!(
                    "Expires {} · Auto-approved {} · High blocked {} · Lifetime {}",
                    exp_hhmm, b.used_ops, cb_blocks, b.total_auto_approved_lifetime
                ),
            };
            draw_chalk_text(
                canvas,
                text_renderer,
                &meta_line,
                sc(inner_x + 8.0),
                sc(card_y + 56.0),
                (inner_w - 16.0) * s,
                10.6 * s,
                [198, 240, 224, 240],
            );
        } else {
            let off_title = match lang {
                UiLang::Ko => "🛡 자율성 버짓: OFF (기본 Fail-Closed 안전 잠금 상태)",
                UiLang::Ja => "🛡 自律性バジェット: OFF（デフォルト Fail-Closed 保護中）",
                UiLang::En => "🛡 Autonomy Budget: OFF (Fail-Closed Safety Default)",
            };
            draw_chalk_text(
                canvas,
                text_renderer,
                off_title,
                sc(inner_x + 10.0),
                sc(card_y + 12.0),
                (inner_w - 20.0) * s,
                12.5 * s,
                [182, 246, 206, 255],
            );
            let off_desc = match lang {
                UiLang::Ko => "현재 모든 로컬 쓰기·외부 호출은 1클릭 수동 승인을 거칩니다. 아래 프리셋으로 시간·횟수 제한 신뢰를 부여할 수 있습니다.",
                UiLang::Ja => "現在すべての書込・外部呼出は1クリック手動承認で保護中です。下のプリセットで時間・回数制限リースを開始できます。",
                UiLang::En => "All local write & external calls require 1-click approval. Click a preset below for a temporary time & quota lease.",
            };
            draw_chalk_text(
                canvas,
                text_renderer,
                off_desc,
                sc(inner_x + 10.0),
                sc(card_y + 38.0),
                (inner_w - 20.0) * s,
                10.8 * s,
                [214, 234, 222, 235],
            );
        }

        // Permanent Hard Circuit Breaker Banner
        let cb_y = card_y + card_h + 7.0;
        let cb_h = 28.0;
        fill_rounded_rect(
            &mut canvas.data,
            w,
            h,
            sc(inner_x - 2.0),
            sc(cb_y),
            sc(inner_w + 4.0),
            sc(cb_h),
            sc(6.0),
            [70, 38, 36, 230],
        );
        let cb_txt = match lang {
            UiLang::Ko => "⚡ 하드 서킷 브레이커 상시 활성: HIGH 위험도 · 외부호출(ExternalCall) · 민감경로는 항상 수동 승인 강제",
            UiLang::Ja => "⚡ ハードサーキット常時有効: HIGHリスク・外部呼出・機密パスは常に手動承認を強制",
            UiLang::En => "⚡ Hard Circuit Breaker ALWAYS ON: HIGH risk, ExternalCall & sensitive paths always require manual approval",
        };
        draw_chalk_text(
            canvas,
            text_renderer,
            cb_txt,
            sc(inner_x + 8.0),
            sc(cb_y + 6.5),
            (inner_w - 16.0) * s,
            10.2 * s,
            [255, 206, 178, 255],
        );

        // 3 One-Click Preset Grant Buttons
        let pbtn_y = cb_y + cb_h + 8.0;
        let pbtn_h = 28.0;
        let pgap = 8.0;
        let pbtn_w = (inner_w - pgap * 2.0) / 3.0;
        for (idx, preset) in crate::agent_budget::BudgetPreset::ALL.iter().enumerate() {
            let pr = LogicalRect {
                x: inner_x + idx as f32 * (pbtn_w + pgap),
                y: pbtn_y,
                w: pbtn_w,
                h: pbtn_h,
            };
            let is_cur = b.active
                && b.lease
                    .as_ref()
                    .and_then(|l| l.preset_id.as_deref())
                    == Some(preset.id());
            let bg = if is_cur {
                [38, 134, 112, 245]
            } else if idx == 0 {
                [42, 102, 76, 235]
            } else if idx == 1 {
                [52, 98, 132, 235]
            } else {
                [76, 86, 128, 235]
            };
            draw_chalk_button(
                canvas,
                text_renderer,
                pr,
                preset.short_button(lang),
                bg,
                [246, 252, 248, 255],
                s,
            );
            hit.budget_presets.push((*preset, pr));
        }

        // Recent Budget Activity Log (up to 3 rows)
        let ev_hdr_y = pbtn_y + pbtn_h + 10.0;
        let ev_hdr = match lang {
            UiLang::Ko => format!("📜 최근 자율성 버짓 활동 ({}건 · 시크릿 자동 마스킹)", b.recent_events.len()),
            UiLang::Ja => format!("📜 最近の自律性バジェット履歴（{}件・機密マスク済）", b.recent_events.len()),
            UiLang::En => format!("📜 Recent Budget Activity ({} · secret-masked)", b.recent_events.len()),
        };
        draw_chalk_text(
            canvas,
            text_renderer,
            &ev_hdr,
            sc(inner_x),
            sc(ev_hdr_y),
            inner_w * s,
            11.4 * s,
            [184, 232, 252, 255],
        );

        let ev_list_y = ev_hdr_y + 21.0;
        let ev_row_h = 26.0;
        let max_ev = (((presets_y - 8.0 - ev_list_y) / ev_row_h).floor() as usize).clamp(1, 3);
        if b.recent_events.is_empty() {
            let empty_ev = match lang {
                UiLang::Ko => "• 기록된 버짓 활동이 없습니다. 위 프리셋이나 /budget 명령으로 시작해 보세요.",
                UiLang::Ja => "• バジェット履歴はまだありません。上のプリセットや /budget で開始できます。",
                UiLang::En => "• No budget events yet. Click a preset above or run /budget.",
            };
            draw_chalk_text(
                canvas,
                text_renderer,
                empty_ev,
                sc(inner_x + 4.0),
                sc(ev_list_y + 4.0),
                inner_w * s,
                10.8 * s,
                [198, 220, 208, 225],
            );
        } else {
            for (idx, ev) in b.recent_events.iter().take(max_ev).enumerate() {
                let ey = ev_list_y + idx as f32 * ev_row_h;
                let (rbg, tag_col) = match ev.kind {
                    crate::agent_budget::BudgetEventKind::CircuitBreakerBlocked => {
                        ([66, 36, 38, 215], [255, 166, 146, 255])
                    }
                    crate::agent_budget::BudgetEventKind::AutoApproved => {
                        ([26, 60, 48, 210], [148, 244, 188, 255])
                    }
                    crate::agent_budget::BudgetEventKind::Granted => {
                        ([28, 56, 68, 210], [156, 228, 255, 255])
                    }
                    _ => ([44, 52, 46, 200], [238, 214, 152, 255]),
                };
                fill_rounded_rect(
                    &mut canvas.data,
                    w,
                    h,
                    sc(inner_x - 2.0),
                    sc(ey),
                    sc(inner_w + 4.0),
                    sc(ev_row_h - 4.0),
                    sc(5.0),
                    rbg,
                );
                let left_meta = truncate_chars(
                    &format!(
                        "{} [{}] {}",
                        ev.timestamp,
                        ev.kind.as_str(),
                        truncate_chars(&ev.action_key, 14)
                    ),
                    34,
                );
                draw_chalk_text(
                    canvas,
                    text_renderer,
                    &left_meta,
                    sc(inner_x + 6.0),
                    sc(ey + 4.0),
                    (inner_w * 0.44) * s,
                    10.2 * s,
                    tag_col,
                );
                draw_chalk_text(
                    canvas,
                    text_renderer,
                    &truncate_chars(&ev.detail, 38),
                    sc(inner_x + inner_w * 0.48),
                    sc(ey + 4.0),
                    (inner_w * 0.50) * s,
                    10.2 * s,
                    [224, 240, 232, 235],
                );
            }
        }
    } else if snap.security_view {
        // === SPEC-AGT-06: Inline Sentinel Policy & Secret-Masked Audit Inspector ===
        let sec_hdr_y = board_y + 50.0;
        let pol_hdr = match lang {
            UiLang::Ko => format!("🔐 활성 상시허가 정책 ({}건 · agent_policy.json)", snap.always_allowed.len()),
            UiLang::Ja => format!("🔐 有効な常時許可ポリシー（{}件・agent_policy.json）", snap.always_allowed.len()),
            UiLang::En => format!("🔐 Active Always-Allow Policies ({} · agent_policy.json)", snap.always_allowed.len()),
        };
        let bswitch_w = 112.0;
        let clr_reserve = if snap.always_allowed.is_empty() { 0.0 } else { 102.0 };
        let bswitch_r = LogicalRect {
            x: inner_x + inner_w - clr_reserve - bswitch_w,
            y: sec_hdr_y - 1.0,
            w: bswitch_w,
            h: 24.0,
        };
        hit.budget_toggle = Some(bswitch_r);
        let bswitch_lbl = if snap.budget.active {
            format!("⏱ 버짓 {}/{}", snap.budget.remaining_ops, snap.budget.max_ops)
        } else {
            match lang {
                UiLang::Ko => "⏱ 자율 버짓 →".to_string(),
                UiLang::Ja => "⏱ 自律予算 →".to_string(),
                UiLang::En => "⏱ Budget →".to_string(),
            }
        };
        draw_chalk_button(
            canvas,
            text_renderer,
            bswitch_r,
            &bswitch_lbl,
            if snap.budget.active {
                [34, 134, 114, 240]
            } else {
                [44, 92, 108, 235]
            },
            [240, 252, 248, 255],
            s,
        );
        draw_chalk_text(
            canvas,
            text_renderer,
            &pol_hdr,
            sc(inner_x),
            sc(sec_hdr_y + 2.0),
            (inner_w - clr_reserve - bswitch_w - 10.0).max(160.0) * s,
            12.4 * s,
            [255, 226, 146, 255],
        );

        if !snap.always_allowed.is_empty() {
            let clr_w = 96.0;
            let clr_r = LogicalRect {
                x: inner_x + inner_w - clr_w,
                y: sec_hdr_y - 1.0,
                w: clr_w,
                h: 24.0,
            };
            hit.clear_all_policies = Some(clr_r);
            let clr_lbl = match lang {
                UiLang::Ko => "🧹 전체 해제",
                UiLang::Ja => "🧹 全解除",
                UiLang::En => "🧹 Clear All",
            };
            draw_chalk_button(
                canvas,
                text_renderer,
                clr_r,
                clr_lbl,
                [146, 62, 58, 235],
                [255, 242, 242, 255],
                s,
            );
        }

        let pol_list_y = sec_hdr_y + 30.0;
        let row_h = 34.0;
        if snap.always_allowed.is_empty() {
            fill_rounded_rect(
                &mut canvas.data,
                w,
                h,
                sc(inner_x - 2.0),
                sc(pol_list_y),
                sc(inner_w + 4.0),
                sc(48.0),
                sc(7.0),
                [28, 66, 48, 220],
            );
            let safe_msg = match lang {
                UiLang::Ko => "✓ 저장된 상시허가 규칙이 없습니다. 모든 로컬 쓰기·외부 호출은 실행 전 1클릭 승인 게이트로 보호됩니다.",
                UiLang::Ja => "✓ 保存された常時許可ルールはありません。すべての書込・外部操作は実行前1クリック承認で保護中です。",
                UiLang::En => "✓ Zero Always-Allow rules active. All write & external actions require 1-click Sentinel approval.",
            };
            draw_chalk_text(
                canvas,
                text_renderer,
                safe_msg,
                sc(inner_x + 8.0),
                sc(pol_list_y + 14.0),
                (inner_w - 16.0) * s,
                11.8 * s,
                [168, 244, 196, 255],
            );
        } else {
            for (idx, key) in snap.always_allowed.iter().take(3).enumerate() {
                let ry = pol_list_y + idx as f32 * row_h;
                fill_rounded_rect(
                    &mut canvas.data,
                    w,
                    h,
                    sc(inner_x - 2.0),
                    sc(ry),
                    sc(inner_w + 4.0),
                    sc(row_h - 5.0),
                    sc(6.0),
                    [48, 64, 46, 215],
                );
                let (desc, risk) = describe_policy_action_key(key, lang);
                let risk_badge = if risk == "external_call" { "[EXT]" } else { "[WRITE]" };
                let row_txt = format!("• {risk_badge} {} — {}", truncate_chars(key, 24), truncate_chars(&desc, 30));
                let rev_w = 74.0;
                let rev_r = LogicalRect {
                    x: inner_x + inner_w - rev_w - 4.0,
                    y: ry + 3.0,
                    w: rev_w,
                    h: 23.0,
                };
                draw_chalk_text(
                    canvas,
                    text_renderer,
                    &row_txt,
                    sc(inner_x + 6.0),
                    sc(ry + 6.0),
                    (inner_w - rev_w - 18.0).max(160.0) * s,
                    11.8 * s,
                    [248, 244, 224, 255],
                );
                let rev_lbl = match lang {
                    UiLang::Ko => "× 해제",
                    UiLang::Ja => "× 解除",
                    UiLang::En => "× Revoke",
                };
                draw_chalk_button(
                    canvas,
                    text_renderer,
                    rev_r,
                    rev_lbl,
                    [156, 72, 58, 235],
                    [255, 244, 240, 255],
                    s,
                );
                hit.revoke_policies.push((key.clone(), rev_r));
            }
        }

        // Divider between Policies and Secret-Masked Audit Log
        let audit_div_y = pol_list_y + 108.0;
        draw_chalk_dashed_line(
            &mut canvas.data,
            w,
            h,
            sc(inner_x),
            sc(audit_div_y),
            sc(inner_w),
            sc(1.5).max(1),
            [206, 224, 214, 115],
        );

        let audit_hdr_y = audit_div_y + 8.0;
        let total_a = snap.audit_total.max(snap.recent_audit.len());
        let audit_hdr = match lang {
            UiLang::Ko => format!("📜 최근 시크릿 마스킹 감사 로그 (총 {}건 · 마스킹 {}건)", total_a, snap.redacted_audit_count),
            UiLang::Ja => format!("📜 最近のシークレット保護監査ログ（計{}件・保護{}件）", total_a, snap.redacted_audit_count),
            UiLang::En => format!("📜 Recent Secret-Masked Audit Log (Total: {} · Redacted: {})", total_a, snap.redacted_audit_count),
        };
        draw_chalk_text(
            canvas,
            text_renderer,
            &audit_hdr,
            sc(inner_x),
            sc(audit_hdr_y),
            inner_w * s,
            12.5 * s,
            [176, 232, 255, 255],
        );

        let audit_list_y = audit_hdr_y + 24.0;
        let audit_row_h = 30.0;
        let max_audit_rows = (((presets_y - 10.0 - audit_list_y) / audit_row_h).floor() as usize).clamp(1, 5);
        if snap.recent_audit.is_empty() {
            let empty_a = match lang {
                UiLang::Ko => "• 기록된 감사 이벤트가 없습니다.",
                UiLang::Ja => "• 記録された監査イベントはまだありません。",
                UiLang::En => "• No Sentinel audit entries recorded yet.",
            };
            draw_chalk_text(
                canvas,
                text_renderer,
                empty_a,
                sc(inner_x + 4.0),
                sc(audit_list_y + 6.0),
                inner_w * s,
                11.8 * s,
                [198, 218, 206, 220],
            );
        } else {
            for (idx, a) in snap.recent_audit.iter().take(max_audit_rows).enumerate() {
                let ay = audit_list_y + idx as f32 * audit_row_h;
                let has_redact = a.detail.contains("[REDACTED") || a.mission_title.contains("[REDACTED");
                let row_bg = if has_redact {
                    [58, 46, 36, 205]
                } else {
                    [24, 52, 39, 190]
                };
                fill_rounded_rect(
                    &mut canvas.data,
                    w,
                    h,
                    sc(inner_x - 2.0),
                    sc(ay),
                    sc(inner_w + 4.0),
                    sc(audit_row_h - 4.0),
                    sc(5.0),
                    row_bg,
                );
                let dec_col = match a.decision.as_str() {
                    "approved" | "always_allowed" | "done" => [154, 242, 186, 255],
                    "rejected" | "revoked" | "cleared" | "blocked" => [255, 168, 138, 255],
                    _ => [174, 224, 250, 255],
                };
                let left_meta = truncate_chars(
                    &format!("{} [{}] {}", a.timestamp, a.decision, truncate_chars(&a.action_key, 13)),
                    36,
                );
                draw_chalk_text(
                    canvas,
                    text_renderer,
                    &left_meta,
                    sc(inner_x + 6.0),
                    sc(ay + 5.0),
                    (inner_w * 0.52) * s,
                    10.6 * s,
                    dec_col,
                );
                let right_detail = truncate_chars(&redact_agent_secrets(&a.detail), 30);
                draw_chalk_text(
                    canvas,
                    text_renderer,
                    &right_detail,
                    sc(inner_x + inner_w * 0.56),
                    sc(ay + 5.0),
                    (inner_w * 0.42) * s,
                    10.6 * s,
                    if has_redact { [255, 212, 146, 255] } else { [214, 232, 222, 235] },
                );
            }
        }
    } else {
    // 6. Active Mission Title + Chalk Progress Bar
    let mission_line = if mission.title.is_empty() {
        match lang {
            UiLang::Ko => "아래 원클릭 비서 프리셋이나 /do 명령으로 작업을 시작해 보세요!",
            UiLang::Ja => "下のワンクリック秘書プリセットか /do で作業を開始できます！",
            UiLang::En => "Click a Secretary preset below or type /do to start a mission!",
        }
    } else {
        mission.title.as_str()
    };
    draw_chalk_text(
        canvas,
        text_renderer,
        &truncate_chars(mission_line, 54),
        sc(inner_x),
        sc(board_y + 50.0),
        inner_w * s,
        14.0 * s,
        [248, 252, 246, 255],
    );

    // Graphical chalk progress bar
    let bar_y = board_y + 74.0;
    let bar_w = (inner_w - 118.0).max(160.0);
    let bar_h = 11.0;
    fill_rounded_rect(
        &mut canvas.data,
        w,
        h,
        sc(inner_x),
        sc(bar_y),
        sc(bar_w),
        sc(bar_h),
        sc(5.0),
        [44, 78, 62, 210],
    );
    let pct = mission.progress_pct().min(100);
    if pct > 0 {
        let fill_w = (bar_w * (pct as f32 / 100.0)).max(10.0);
        let bar_col = if mission.status == MissionStatus::WaitingApproval {
            [255, 198, 118, 245]
        } else {
            [148, 236, 178, 245]
        };
        fill_rounded_rect(
            &mut canvas.data,
            w,
            h,
            sc(inner_x + 1.0),
            sc(bar_y + 1.0),
            sc((fill_w - 2.0).max(6.0)),
            sc(bar_h - 2.0),
            sc(4.0),
            bar_col,
        );
    }
    let pct_label = format!(
        "{}% ({}/{})",
        pct,
        mission.completed_count(),
        mission.steps.len()
    );
    draw_chalk_text(
        canvas,
        text_renderer,
        &pct_label,
        sc(inner_x + bar_w + 10.0),
        sc(bar_y - 3.0),
        108.0 * s,
        12.5 * s,
        [236, 248, 238, 245],
    );

    // 7. Mission Steps Checklist (Chalk Typography)
    let approval_h = if mission.pending_approval.is_some() {
        138.0
    } else {
        56.0
    };
    let bottom_zone_y = presets_y - approval_h - 8.0;
    let steps_start_y = board_y + 98.0;
    let step_row_h = if mission.pending_approval.is_some() {
        32.0
    } else {
        34.0
    };
    let max_steps = (((bottom_zone_y - steps_start_y) / step_row_h).floor() as usize).clamp(1, 7);

    if mission.steps.is_empty() {
        let empty_tips: [&str; 3] = match lang {
            UiLang::Ko => [
                "• 읽기 전용 작업(일정·메모·노트 점검)은 안전하게 자동 실행됩니다.",
                "• 로컬 저장·수정 단계는 실행 직전 칠판과 말풍선에서 원클릭 승인을 요청합니다.",
                "• 사쿠라·우뉴가 노란 안전모 + 분필 엔지니어 모드로 진척을 보고해 드립니다.",
            ],
            UiLang::Ja => [
                "• 読取専用タスク（予定・メモ・ノート点検）は自動で安全に実行されます。",
                "• 保存・変更ステップは実行前に黒板と吹き出しでワンクリック承認を求めます。",
                "• さくら＆うにゅうが安全帽＋チョークのエンジニア姿で進捗を報告します。",
            ],
            UiLang::En => [
                "• Read-only tasks (schedule, memos, notes audit) run automatically & safely.",
                "• Local write steps pause for 1-click approval right here on the Chalkboard.",
                "• Sakura & Unyu switch to Yellow Hard Hat + Chalk Engineer Mode automatically.",
            ],
        };
        for (idx, tip) in empty_tips.iter().enumerate() {
            draw_chalk_text(
                canvas,
                text_renderer,
                tip,
                sc(inner_x + 4.0),
                sc(steps_start_y + 8.0 + idx as f32 * 30.0),
                (inner_w - 8.0) * s,
                12.5 * s,
                [214, 232, 220, 235],
            );
        }
    } else {
        // When space is tight (e.g., min height 400px with active approval card), keep the active/waiting step in view.
        let step_window_start = if mission.steps.len() > max_steps {
            if let Some(focus_idx) = mission
                .steps
                .iter()
                .position(|st| matches!(st.status, StepStatus::WaitingApproval | StepStatus::Running))
            {
                focus_idx.saturating_add(1).saturating_sub(max_steps)
            } else {
                0
            }
        } else {
            0
        };
        for (idx, step) in mission
            .steps
            .iter()
            .skip(step_window_start)
            .take(max_steps)
            .enumerate()
        {
            let ry = steps_start_y + idx as f32 * step_row_h;
            if matches!(step.status, StepStatus::Running | StepStatus::WaitingApproval) {
                let hi_col = if step.status == StepStatus::WaitingApproval {
                    [126, 74, 48, 120]
                } else {
                    [82, 106, 62, 115]
                };
                fill_rounded_rect(
                    &mut canvas.data,
                    w,
                    h,
                    sc(inner_x - 6.0),
                    sc(ry - 2.0),
                    sc(inner_w + 12.0),
                    sc(step_row_h - 4.0),
                    sc(6.0),
                    hi_col,
                );
            }
            let row_txt = format!(
                "{} {}. {}",
                step.status.chalk_glyph(),
                step.id,
                truncate_chars(&step.title, 34)
            );
            draw_chalk_text(
                canvas,
                text_renderer,
                &row_txt,
                sc(inner_x),
                sc(ry + 1.0),
                (inner_w * 0.64) * s,
                13.0 * s,
                step.status.chalk_color(),
            );
            let right_note = if !step.result.is_empty() {
                truncate_chars(&step.result, 24)
            } else {
                format!("[{}]", step.permission.badge(lang))
            };
            draw_chalk_text(
                canvas,
                text_renderer,
                &right_note,
                sc(inner_x + inner_w * 0.65),
                sc(ry + 3.0),
                (inner_w * 0.35) * s,
                11.0 * s,
                [198, 218, 206, 225],
            );
        }
    }

    // 8. Sentinel Approval Callout Box (Risk/Trust Badges + Inline Diff Preview + Clickable Chalk Buttons)
    //    OR Summary & Recent Audit Box (`SPEC-AGT-07`)
    if let Some(ref pend) = mission.pending_approval {
        let assess = assess_pending_approval(pend, lang);
        let (card_bg, card_accent) = assess.level.card_colors();
        let (risk_bg, risk_fg) = assess.level.pill_colors();
        fill_rounded_rect(
            &mut canvas.data,
            w,
            h,
            sc(inner_x - 4.0),
            sc(bottom_zone_y),
            sc(inner_w + 8.0),
            sc(approval_h),
            sc(8.0),
            card_bg,
        );
        draw_chalk_dashed_line(
            &mut canvas.data,
            w,
            h,
            sc(inner_x + 4.0),
            sc(bottom_zone_y + 2.0),
            sc(inner_w - 8.0),
            sc(1.5).max(1),
            card_accent,
        );

        // Row 1: Risk & Trust Score Pill + Reversibility/Scope Pill + Summary
        let badge_y = bottom_zone_y + 7.0;
        let risk_pill_w = 86.0;
        let risk_pill_h = 20.0;
        fill_rounded_rect(
            &mut canvas.data,
            w,
            h,
            sc(inner_x + 4.0),
            sc(badge_y),
            sc(risk_pill_w),
            sc(risk_pill_h),
            sc(5.0),
            risk_bg,
        );
        let risk_pill_txt = format!("{} · {}", assess.level.short_code(), assess.trust_score);
        draw_chalk_text(
            canvas,
            text_renderer,
            &risk_pill_txt,
            sc(inner_x + 11.0),
            sc(badge_y + 3.0),
            (risk_pill_w - 10.0) * s,
            10.8 * s,
            risk_fg,
        );

        let scope_x = inner_x + 4.0 + risk_pill_w + 6.0;
        let scope_w = if inner_w >= 540.0 { 128.0 } else { 112.0 };
        fill_rounded_rect(
            &mut canvas.data,
            w,
            h,
            sc(scope_x),
            sc(badge_y),
            sc(scope_w),
            sc(risk_pill_h),
            sc(5.0),
            [30, 56, 46, 225],
        );
        draw_chalk_text(
            canvas,
            text_renderer,
            &truncate_chars(&assess.scope_badge, 18),
            sc(scope_x + 6.0),
            sc(badge_y + 3.0),
            (scope_w - 8.0) * s,
            10.0 * s,
            [216, 240, 228, 245],
        );

        let sum_x = scope_x + scope_w + 8.0;
        let sum_w = (inner_x + inner_w - sum_x - 2.0).max(120.0);
        let max_sum_chars = if inner_w >= 560.0 { 52 } else { 26 };
        draw_chalk_text(
            canvas,
            text_renderer,
            &truncate_chars(&pend.summary, max_sum_chars),
            sc(sum_x),
            sc(badge_y + 2.5),
            sum_w * s,
            11.2 * s,
            [255, 226, 174, 255],
        );

        // Row 2: Dark Inline Diff / Impact Preview Box (up to 3 secret-redacted lines)
        let diff_box_y = bottom_zone_y + 32.0;
        let diff_box_h = 62.0;
        fill_rounded_rect(
            &mut canvas.data,
            w,
            h,
            sc(inner_x + 4.0),
            sc(diff_box_y),
            sc(inner_w - 8.0),
            sc(diff_box_h),
            sc(6.0),
            [20, 34, 28, 225],
        );
        let max_diff_chars = if inner_w >= 560.0 { 72 } else { 50 };
        for (idx, dl) in assess.diff_lines.iter().take(3).enumerate() {
            let line_y = diff_box_y + 4.0 + idx as f32 * 18.5;
            draw_chalk_text(
                canvas,
                text_renderer,
                &truncate_chars(&dl.formatted(), max_diff_chars),
                sc(inner_x + 11.0),
                sc(line_y),
                (inner_w - 22.0) * s,
                10.5 * s,
                dl.kind.chalk_color(),
            );
        }

        // Row 3: Clickable Chalk Action Buttons (+ Right Safety Hint when wide enough)
        let btn_y = bottom_zone_y + 101.0;
        let btn_h = 28.0;
        let btn_w1 = 112.0;
        let btn_w2 = 138.0;
        let btn_w3 = 104.0;
        let r1 = LogicalRect { x: inner_x + 4.0, y: btn_y, w: btn_w1, h: btn_h };
        let r2 = LogicalRect { x: r1.x + btn_w1 + 8.0, y: btn_y, w: btn_w2, h: btn_h };
        let r3 = LogicalRect { x: r2.x + btn_w2 + 8.0, y: btn_y, w: btn_w3, h: btn_h };
        hit.approve_once = Some(r1);
        hit.approve_always = Some(r2);
        hit.reject = Some(r3);

        let (lbl_ok, lbl_always, lbl_no) = match lang {
            UiLang::Ko => ("✓ 허용", "✓ 항상 허용", "× 거절"),
            UiLang::Ja => ("✓ 許可", "✓ 常に許可", "× 却下"),
            UiLang::En => ("✓ Allow", "✓ Always OK", "× Reject"),
        };
        let always_bg = if assess.level == ApprovalRiskLevel::High {
            [68, 82, 98, 225]
        } else {
            [48, 108, 148, 240]
        };
        draw_chalk_button(canvas, text_renderer, r1, lbl_ok, [42, 128, 84, 240], [244, 255, 246, 255], s);
        draw_chalk_button(canvas, text_renderer, r2, lbl_always, always_bg, [240, 250, 255, 255], s);
        draw_chalk_button(canvas, text_renderer, r3, lbl_no, [148, 62, 62, 240], [255, 242, 242, 255], s);

        let hint_x = r3.x + r3.w + 10.0;
        let hint_w = inner_x + inner_w - hint_x - 2.0;
        if hint_w >= 120.0 {
            let safety_note = if assess.level == ApprovalRiskLevel::High && snap.budget.active {
                match lang {
                    UiLang::Ko => "⚡ 서킷 브레이커: 버짓 차단",
                    UiLang::Ja => "⚡ サーキット遮断: 手動必須",
                    UiLang::En => "⚡ Circuit Breaker: Manual",
                }
            } else if assess.secret_redacted {
                match lang {
                    UiLang::Ko => "🛡 시크릿 자동 마스킹됨",
                    UiLang::Ja => "🛡 機密自動マスク済",
                    UiLang::En => "🛡 Secrets redacted",
                }
            } else if assess.level == ApprovalRiskLevel::High {
                match lang {
                    UiLang::Ko => "⚠ 1회 허용 권장",
                    UiLang::Ja => "⚠ 1回許可を推奨",
                    UiLang::En => "⚠ Prefer Allow Once",
                }
            } else {
                match lang {
                    UiLang::Ko => "🛡 감사 로그 자동 기록",
                    UiLang::Ja => "🛡 監査ログ自動記録",
                    UiLang::En => "🛡 Audit log recorded",
                }
            };
            let note_col = if assess.level == ApprovalRiskLevel::High {
                [255, 178, 152, 235]
            } else {
                [186, 214, 198, 225]
            };
            draw_chalk_text(
                canvas,
                text_renderer,
                safety_note,
                sc(hint_x),
                sc(btn_y + 7.0),
                hint_w * s,
                10.2 * s,
                note_col,
            );
        }
    } else {
        fill_rounded_rect(
            &mut canvas.data,
            w,
            h,
            sc(inner_x - 4.0),
            sc(bottom_zone_y),
            sc(inner_w + 8.0),
            sc(approval_h),
            sc(7.0),
            [24, 52, 39, 200],
        );
        let sum_line = mission
            .summary_lines
            .first()
            .map(|s| s.as_str())
            .unwrap_or(match lang {
                UiLang::Ko => "모든 변경 작업은 감사 로그(~/.nanikaai/agent_audit.json)에 안전 기록됩니다.",
                UiLang::Ja => "すべての変更操作は監査ログ(~/.nanikaai/agent_audit.json)へ記録されます。",
                UiLang::En => "All actions are recorded in the secret-masked audit log.",
            });
        draw_chalk_text(
            canvas,
            text_renderer,
            &truncate_chars(sum_line, 66),
            sc(inner_x + 6.0),
            sc(bottom_zone_y + 8.0),
            (inner_w - 12.0) * s,
            11.5 * s,
            [220, 244, 228, 240],
        );
        if let Some(last_audit) = snap.recent_audit.first() {
            let audit_txt = format!(
                "Audit · {} · {} ({})",
                last_audit.timestamp, last_audit.action_key, last_audit.decision
            );
            draw_chalk_text(
                canvas,
                text_renderer,
                &truncate_chars(&audit_txt, 66),
                sc(inner_x + 6.0),
                sc(bottom_zone_y + 30.0),
                (inner_w - 12.0) * s,
                10.5 * s,
                [168, 198, 182, 215],
            );
        }
    }
    } // end if snap.security_view else

    // 9. Four 1-Click Secretary Preset Chips above the Chalk Tray
    draw_chalk_dashed_line(
        &mut canvas.data,
        w,
        h,
        sc(inner_x),
        sc(presets_y - 6.0),
        sc(inner_w),
        sc(1.5).max(1),
        [206, 224, 214, 110],
    );
    let gap = 8.0f32;
    let chip_w = (inner_w - gap * 3.0) / 4.0;
    let chip_h = 28.0;
    for (idx, preset) in SecretaryPreset::ALL.iter().enumerate() {
        let cx = inner_x + idx as f32 * (chip_w + gap);
        let rect = LogicalRect {
            x: cx,
            y: presets_y + 2.0,
            w: chip_w,
            h: chip_h,
        };
        hit.presets[idx] = (*preset, rect);
        let is_selected = mission.preset_id.as_deref() == Some(preset.id());
        let bg = if is_selected {
            [62, 118, 90, 245]
        } else {
            [36, 72, 56, 230]
        };
        draw_chalk_button(
            canvas,
            text_renderer,
            rect,
            preset.chip_label(lang),
            bg,
            [248, 252, 244, 255],
            s,
        );
    }

    // 10. Bottom Wooden Chalk Tray + Colorful Chalk Sticks + Wooden Eraser + Resize Grip
    let tray_y = board_y + board_h + 2.0;
    fill_rounded_rect(
        &mut canvas.data,
        w,
        h,
        sc(12.0),
        sc(tray_y),
        sc(lw - 24.0),
        sc(tray_h),
        sc(5.0),
        [124, 80, 46, 255],
    );
    fill_rect(
        &mut canvas.data,
        w,
        h,
        sc(16.0),
        sc(tray_y + 2.0),
        sc(lw - 32.0),
        sc(3.0).max(1),
        [176, 126, 78, 195],
    );
    // White, yellow, and pastel-pink chalk sticks resting on tray
    fill_rounded_rect(&mut canvas.data, w, h, sc(42.0), sc(tray_y - 4.0), sc(48.0), sc(8.0), sc(3.0), [248, 250, 252, 255]);
    fill_rounded_rect(&mut canvas.data, w, h, sc(102.0), sc(tray_y - 4.0), sc(42.0), sc(8.0), sc(3.0), [254, 230, 124, 255]);
    fill_rounded_rect(&mut canvas.data, w, h, sc(154.0), sc(tray_y - 4.0), sc(36.0), sc(8.0), sc(3.0), [250, 196, 206, 255]);
    // Felt-backed chalkboard eraser
    let ex = lw - 122.0;
    fill_rounded_rect(&mut canvas.data, w, h, sc(ex), sc(tray_y - 8.0), sc(68.0), sc(14.0), sc(3.0), [72, 76, 86, 255]);
    fill_rounded_rect(&mut canvas.data, w, h, sc(ex + 2.0), sc(tray_y - 12.0), sc(64.0), sc(7.0), sc(3.0), [182, 134, 84, 255]);

    // Corner resize grip dots
    for i in 0..3 {
        let gx = lw - 18.0 - i as f32 * 5.0;
        let gy = lh - 18.0;
        fill_rect(&mut canvas.data, w, h, sc(gx), sc(gy), sc(2.5).max(1), sc(2.5).max(1), [224, 198, 166, 190]);
    }

    hit
}

fn draw_chalk_button(
    canvas: &mut RgbaBitmap,
    text_renderer: &mut TextRenderer,
    rect: LogicalRect,
    label: &str,
    bg: [u8; 4],
    fg: [u8; 4],
    s: f32,
) {
    let sc = |v: f32| -> i32 { (v * s).round() as i32 };
    let w = canvas.width;
    let h = canvas.height;
    fill_rounded_rect(
        &mut canvas.data,
        w,
        h,
        sc(rect.x),
        sc(rect.y),
        sc(rect.w),
        sc(rect.h),
        sc(6.0),
        bg,
    );
    draw_chalk_text(
        canvas,
        text_renderer,
        label,
        sc(rect.x + 8.0),
        sc(rect.y + 6.0),
        (rect.w - 12.0).max(24.0) * s,
        11.5 * s,
        fg,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_chalk_text(
    canvas: &mut RgbaBitmap,
    text_renderer: &mut TextRenderer,
    text: &str,
    x: i32,
    y: i32,
    max_w: f32,
    font_px: f32,
    color: [u8; 4],
) {
    if text.trim().is_empty() {
        return;
    }
    let clip_x1 = (x + max_w.round() as i32).min(canvas.width as i32);
    text_renderer.draw_inline_text(
        canvas,
        text,
        x,
        y,
        x.max(0),
        clip_x1.max(x + 16),
        font_px,
        font_px * 1.28,
        (color[0], color[1], color[2]),
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_chalk_dashed_line(
    rgba: &mut [u8],
    w: u32,
    h: u32,
    x0: i32,
    y: i32,
    len: i32,
    thick: i32,
    color: [u8; 4],
) {
    let dash = (thick * 5).max(8);
    let step = dash + (thick * 3).max(4);
    let mut x = x0;
    let end = x0 + len;
    while x < end {
        let seg = dash.min(end - x);
        fill_rect(rgba, w, h, x, y, seg, thick, color);
        x += step;
    }
}

#[allow(clippy::too_many_arguments)]
fn fill_rect(
    rgba: &mut [u8],
    w: u32,
    h: u32,
    x: i32,
    y: i32,
    rw: i32,
    rh: i32,
    color: [u8; 4],
) {
    if rw <= 0 || rh <= 0 || color[3] == 0 {
        return;
    }
    let x0 = x.max(0) as u32;
    let y0 = y.max(0) as u32;
    let x1 = (x + rw).min(w as i32).max(0) as u32;
    let y1 = (y + rh).min(h as i32).max(0) as u32;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let row_stride = (w as usize) * 4;
    if color[3] == 255 {
        for py in y0..y1 {
            let s = (py as usize) * row_stride + (x0 as usize) * 4;
            let e = (py as usize) * row_stride + (x1 as usize) * 4;
            if e > rgba.len() {
                break;
            }
            for pix in rgba[s..e].chunks_exact_mut(4) {
                pix.copy_from_slice(&color);
            }
        }
        return;
    }
    let sa = color[3] as u32;
    let inv = 255 - sa;
    let sr = color[0] as u32 * sa;
    let sg = color[1] as u32 * sa;
    let sb = color[2] as u32 * sa;
    for py in y0..y1 {
        let s = (py as usize) * row_stride + (x0 as usize) * 4;
        let e = (py as usize) * row_stride + (x1 as usize) * 4;
        if e > rgba.len() {
            break;
        }
        for pix in rgba[s..e].chunks_exact_mut(4) {
            let da = pix[3] as u32;
            if da == 255 {
                let rx = sr + pix[0] as u32 * inv + 128;
                let gx = sg + pix[1] as u32 * inv + 128;
                let bx = sb + pix[2] as u32 * inv + 128;
                pix[0] = ((rx + (rx >> 8)) >> 8) as u8;
                pix[1] = ((gx + (gx >> 8)) >> 8) as u8;
                pix[2] = ((bx + (bx >> 8)) >> 8) as u8;
                continue;
            }
            let da_inv = (da * inv + 127) / 255;
            let out_a = sa + da_inv;
            if out_a == 0 {
                continue;
            }
            let half = out_a / 2;
            pix[0] = ((sr + pix[0] as u32 * da_inv + half) / out_a).min(255) as u8;
            pix[1] = ((sg + pix[1] as u32 * da_inv + half) / out_a).min(255) as u8;
            pix[2] = ((sb + pix[2] as u32 * da_inv + half) / out_a).min(255) as u8;
            pix[3] = out_a.min(255) as u8;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn fill_rounded_rect(
    rgba: &mut [u8],
    w: u32,
    h: u32,
    x: i32,
    y: i32,
    rw: i32,
    rh: i32,
    radius: i32,
    color: [u8; 4],
) {
    if rw <= 0 || rh <= 0 || color[3] == 0 {
        return;
    }
    let r = radius.max(0).min(rw / 2).min(rh / 2);
    if r == 0 {
        fill_rect(rgba, w, h, x, y, rw, rh, color);
        return;
    }
    // Fast scanline split: fill the unrounded interior band directly with slice-level fill_rect
    let mid_h = rh - 2 * r;
    if mid_h > 0 {
        fill_rect(rgba, w, h, x, y + r, rw, mid_h, color);
    }
    // Top & bottom rounded corner strips: compute horizontal inset once per scanline!
    let r2 = (r as i64) * (r as i64);
    for dy_i in 0..r {
        let dy = (r - dy_i) as i64;
        let rem = (r2 - dy * dy).max(0) as f64;
        let dx = (rem.sqrt().floor() as i32).min(r);
        let inset = (r - dx).max(0);
        let span_w = rw - 2 * inset;
        if span_w > 0 {
            fill_rect(rgba, w, h, x + inset, y + dy_i, span_w, 1, color);
            fill_rect(rgba, w, h, x + inset, y + rh - 1 - dy_i, span_w, 1, color);
        }
    }
}

/// Same visual output as `fill_rounded_rect`, but skips the guaranteed-overwritten inner rectangle
/// `(ex0, ey0, ex1, ey1)` to eliminate millions of redundant shadow/frame pixel blends.
#[allow(clippy::too_many_arguments)]
fn fill_rounded_rect_excluding(
    rgba: &mut [u8],
    w: u32,
    h: u32,
    x: i32,
    y: i32,
    rw: i32,
    rh: i32,
    radius: i32,
    color: [u8; 4],
    excl: (i32, i32, i32, i32),
) {
    if rw <= 0 || rh <= 0 || color[3] == 0 {
        return;
    }
    let (ex0, ey0, ex1, ey1) = excl;
    if ex0 >= ex1 || ey0 >= ey1 {
        fill_rounded_rect(rgba, w, h, x, y, rw, rh, radius, color);
        return;
    }
    let fill_span_excl = |buf: &mut [u8], sx: i32, sy: i32, sw: i32, sh: i32| {
        if sw <= 0 || sh <= 0 {
            return;
        }
        let sx1 = sx + sw;
        let sy1 = sy + sh;
        if sx1 <= ex0 || sx >= ex1 || sy1 <= ey0 || sy >= ey1 {
            fill_rect(buf, w, h, sx, sy, sw, sh, color);
            return;
        }
        // Top strip above exclusion
        if sy < ey0 {
            fill_rect(buf, w, h, sx, sy, sw, ey0 - sy, color);
        }
        // Bottom strip below exclusion
        if sy1 > ey1 {
            fill_rect(buf, w, h, sx, ey1, sw, sy1 - ey1, color);
        }
        // Middle left/right strips flanking exclusion
        let my0 = sy.max(ey0);
        let my1 = sy1.min(ey1);
        if my1 > my0 {
            if sx < ex0 {
                fill_rect(buf, w, h, sx, my0, ex0 - sx, my1 - my0, color);
            }
            if sx1 > ex1 {
                fill_rect(buf, w, h, ex1, my0, sx1 - ex1, my1 - my0, color);
            }
        }
    };

    let r = radius.max(0).min(rw / 2).min(rh / 2);
    if r == 0 {
        fill_span_excl(rgba, x, y, rw, rh);
        return;
    }
    let mid_h = rh - 2 * r;
    if mid_h > 0 {
        fill_span_excl(rgba, x, y + r, rw, mid_h);
    }
    let r2 = (r as i64) * (r as i64);
    for dy_i in 0..r {
        let dy = (r - dy_i) as i64;
        let rem = (r2 - dy * dy).max(0) as f64;
        let dx = (rem.sqrt().floor() as i32).min(r);
        let inset = (r - dx).max(0);
        let span_w = rw - 2 * inset;
        if span_w > 0 {
            fill_span_excl(rgba, x + inset, y + dy_i, span_w, 1);
            fill_span_excl(rgba, x + inset, y + rh - 1 - dy_i, span_w, 1);
        }
    }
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
            "nanikaai_agent_sec_{tag}_{}_{}",
            std::process::id(),
            ns
        ));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn redact_secrets_masks_api_keys_and_private_keys() {
        let sk_tok = ["sk-", "proj-1234567890abcdef"].concat();
        let g_tok = ["AIza", "SyD1234567890abcd"].concat();
        let pem_hdr = ["-----BEGIN ", "PRIVATE KEY-----"].concat();
        let raw = format!("Use {sk_tok} and {g_tok}\n{pem_hdr}\nabc");
        let masked = redact_agent_secrets(&raw);
        assert!(!masked.contains(&sk_tok));
        assert!(!masked.contains(&g_tok));
        assert!(!masked.contains(&pem_hdr));
        assert!(masked.contains("[REDACTED]"));
        assert!(masked.contains("[REDACTED_SECRET]"));
    }

    #[test]
    fn preset_approval_gate_and_always_allow_persistence_work() {
        let _lock = acquire_test_lock();
        let dir = fresh_dir("gate");
        set_agent_storage_dir(dir.clone());
        let _ = clear_always_allowed_policy(None);

        let snap = run_secretary_preset(
            SecretaryPreset::MorningPrep,
            &dir,
            None,
            &[],
            UiLang::Ko,
        );
        assert_eq!(snap.mission.status, MissionStatus::WaitingApproval);
        assert!(snap.mission.pending_approval.is_some());
        assert!(snap.engineer_mode_auto);

        let resolved = resolve_pending_approval(true, true, Some(&dir), UiLang::Ko)
            .expect("approve always");
        assert_eq!(resolved.mission.status, MissionStatus::Completed);
        assert!(resolved.always_allowed.contains(&"diary_sync".to_string()));

        // Policy persists atomically to disk
        let loaded_policy = load_policy_from(&dir);
        assert!(loaded_policy.contains("diary_sync"));
        let loaded_audit = load_audit_log_from(&dir);
        assert!(!loaded_audit.is_empty());

        // Second run auto-executes without blocking
        let snap2 = run_secretary_preset(
            SecretaryPreset::MorningPrep,
            &dir,
            None,
            &[],
            UiLang::Ko,
        );
        assert_eq!(snap2.mission.status, MissionStatus::Completed);
        let _ = clear_always_allowed_policy(None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn chalkboard_renders_rich_pixels_and_hits_inline_buttons() {
        let _lock = acquire_test_lock();
        let dir = fresh_dir("render");
        set_agent_storage_dir(dir.clone());
        let _ = clear_always_allowed_policy(None);
        let snap = run_secretary_preset(
            SecretaryPreset::DailyWrapup,
            &dir,
            None,
            &[],
            UiLang::Ko,
        );
        assert_eq!(snap.mission.status, MissionStatus::WaitingApproval);

        let mut tr = TextRenderer::new();
        let mut bmp = RgbaBitmap {
            width: 0,
            height: 0,
            data: Vec::new(),
        };
        let hit = render_chalkboard_into(
            &mut bmp,
            &snap,
            &mut tr,
            CHALKBOARD_LOGICAL_W,
            CHALKBOARD_LOGICAL_H,
            1.0,
            UiLang::Ko,
            false,
        );
        assert_eq!(bmp.width, CHALKBOARD_LOGICAL_W);
        assert_eq!(bmp.height, CHALKBOARD_LOGICAL_H);
        let opaque = bmp.data.chunks_exact(4).filter(|p| p[3] > 200).count();
        assert!(opaque > 250_000, "chalkboard should be richly opaque: {opaque}");

        let r_ok = hit.approve_once.expect("approve_once rect");
        assert_eq!(
            hit.hit_test((r_ok.x + 10.0) as f64, (r_ok.y + 10.0) as f64),
            ChalkboardClickAction::ApproveOnce
        );
        let (_, r_p0) = hit.presets[0];
        assert_eq!(
            hit.hit_test((r_p0.x + 10.0) as f64, (r_p0.y + 10.0) as f64),
            ChalkboardClickAction::RunPreset(SecretaryPreset::MorningPrep)
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn spec_agt_06_security_inspector_revoke_audit_filter_and_min_width_layout() {
        let _lock = acquire_test_lock();
        let dir = fresh_dir("sec_inspector");
        set_agent_storage_dir(dir.clone());
        let _ = clear_always_allowed_policy(None);
        let _ = clear_audit_log();

        // Trigger a gated preset with a synthetic secret so audit records redacted token
        let syn_tok = ["sk-", "test-sentinel-9876543210"].concat();
        let clip = format!("- Deploy with token {syn_tok}\n- Review docs");
        let _ = run_secretary_preset(
            SecretaryPreset::ClipboardTriage,
            &dir,
            Some(&clip),
            &[],
            UiLang::Ko,
        );
        let resolved = resolve_pending_approval(true, true, Some(&dir), UiLang::Ko)
            .expect("approve always");
        assert!(!resolved.always_allowed.is_empty());
        let first_key = resolved.always_allowed[0].clone();

        // Toggle Security Inspector view and verify non-overlapping header controls even at 520px min width
        let sec_snap = set_security_view(true);
        assert!(sec_snap.security_view);
        assert!(sec_snap.always_allowed.contains(&first_key));

        let mut tr = TextRenderer::new();
        let mut bmp = RgbaBitmap::new_transparent(16, 16);
        let hit = render_chalkboard_into(
            &mut bmp,
            &sec_snap,
            &mut tr,
            CHALKBOARD_MIN_W,
            CHALKBOARD_LOGICAL_H,
            1.0,
            UiLang::Ko,
            false,
        );
        assert!(hit.security_toggle.x + hit.security_toggle.w <= hit.md_copy.x);
        assert!(hit.md_copy.x + hit.md_copy.w <= hit.close.x);
        assert_eq!(
            hit.hit_test(
                (hit.security_toggle.x + 8.0) as f64,
                (hit.security_toggle.y + 8.0) as f64
            ),
            ChalkboardClickAction::ToggleSecurityView
        );
        let clr = hit.clear_all_policies.expect("clear all rect");
        assert_eq!(
            hit.hit_test((clr.x + 8.0) as f64, (clr.y + 8.0) as f64),
            ChalkboardClickAction::ClearAllPolicies
        );
        assert!(!hit.revoke_policies.is_empty());
        let (_, rev_r) = &hit.revoke_policies[0];
        assert_eq!(
            hit.hit_test((rev_r.x + 8.0) as f64, (rev_r.y + 8.0) as f64),
            ChalkboardClickAction::RevokePolicy(0)
        );

        // Zero-scroll balloon hub must NOT put \n between \q choices and must NOT leak raw secrets
        let hub = build_security_policy_balloon_script(UiLang::Ko);
        assert!(hub.contains("__agent_open_security__"));
        assert!(!hub.contains("]\\n\\q["));
        assert!(!hub.contains(&syn_tok));

        // JSON status & Markdown report contain zero raw secret tokens
        let st = security_status_json(10, None, UiLang::Ko);
        assert_eq!(st["ok"], true);
        assert_eq!(st["policy_count"], 1);
        assert!(!st.to_string().contains(&syn_tok));
        let md = export_security_audit_markdown(UiLang::Ko);
        assert!(md.contains("agent_policy.json"));
        assert!(!md.contains(&syn_tok));

        // Revoke single rule and verify empty key error
        assert!(revoke_policy_rule("   ").is_err());
        let (after_rev, removed) = revoke_policy_rule(&first_key).expect("revoke ok");
        assert!(removed);
        assert!(after_rev.always_allowed.is_empty());

        let _ = set_security_view(false);
        let _ = clear_audit_log();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn approval_risk_assessment_and_inline_diff_preview_rendering() {
        let _lock = acquire_test_lock();
        let dir = fresh_dir("risk_preview");
        set_agent_storage_dir(dir.clone());
        let _ = clear_always_allowed_policy(None);

        // 1. Low-risk clipboard wrap-up export
        let wrap_pend = PendingApproval {
            step_id: 4,
            action_key: "daily_wrapup_export".to_string(),
            title: "Export wrap-up".to_string(),
            summary: "Export daily Markdown to clipboard?".to_string(),
            permission: StepPermission::WriteLocal,
            payload_preview: "Focus 50m".to_string(),
            preview_lines: vec![ApprovalDiffLine::new(
                ApprovalDiffKind::Add,
                "[Clipboard] Daily Wrap-Up Markdown",
            )],
            reversible: true,
            target_scope: "clipboard".to_string(),
        };
        let low = assess_pending_approval(&wrap_pend, UiLang::Ko);
        assert_eq!(low.level, ApprovalRiskLevel::Low);
        assert!(low.trust_score >= 85);
        assert!(low.reversible);

        // 2. Medium-risk reversible folder organize with file move diffs
        let org_pend = PendingApproval {
            step_id: 3,
            action_key: "folder_organize".to_string(),
            title: "Move files".to_string(),
            summary: "Move 2 files safely".to_string(),
            permission: StepPermission::WriteLocal,
            payload_preview: "Documents: 1, Images: 1".to_string(),
            preview_lines: vec![
                ApprovalDiffLine::new(ApprovalDiffKind::Modify, "report.pdf -> Documents/report.pdf"),
                ApprovalDiffLine::new(ApprovalDiffKind::Modify, "photo.png -> Images/photo.png"),
            ],
            reversible: true,
            target_scope: "local_folder".to_string(),
        };
        let med = assess_pending_approval(&org_pend, UiLang::Ko);
        assert_eq!(med.level, ApprovalRiskLevel::Medium);
        assert!(med.reversible);
        assert_eq!(med.diff_lines.len(), 2);
        assert_eq!(med.diff_lines[0].formatted(), "~ report.pdf -> Documents/report.pdf");

        // 3. High-risk external MCP call with synthetic secret auto-redacted
        let syn_tok = ["ghp", "_riskpreview0123456789abcdef"].concat();
        let mcp_pend = PendingApproval {
            step_id: 3,
            action_key: "mcp_hub_call".to_string(),
            title: "Call external MCP".to_string(),
            summary: "Run local-notes/create_note".to_string(),
            permission: StepPermission::ExternalCall,
            payload_preview: redact_agent_secrets(&format!("{{\"token\":\"{syn_tok}\"}}")),
            preview_lines: vec![
                ApprovalDiffLine::new(ApprovalDiffKind::External, "[127.0.0.1] local-notes/create_note"),
                ApprovalDiffLine::new(ApprovalDiffKind::Add, &format!("args: token={syn_tok}")),
            ],
            reversible: false,
            target_scope: "external_mcp_127.0.0.1".to_string(),
        };
        let high = assess_pending_approval(&mcp_pend, UiLang::Ko);
        assert_eq!(high.level, ApprovalRiskLevel::High);
        assert!(high.secret_redacted);
        assert!(high.trust_score < 50);
        assert!(!high.diff_lines.iter().any(|l| l.text.contains(&syn_tok)));
        assert!(high.diff_lines.iter().any(|l| l.text.contains("[REDACTED]")));

        // 4. Render Chalkboard with approval card at minimum 520x400 size and verify non-overlapping action buttons
        let _ = start_custom_mission(
            "MCP External Call",
            &["Check boundary".to_string(), "Invoke tool".to_string()],
            StepPermission::ReadOnly,
            None,
            UiLang::Ko,
        );
        let snap = request_step_approval_with_preview(
            2,
            "mcp_hub_call",
            "Run local-notes/create_note",
            StepPermission::ExternalCall,
            Some("{\"title\":\"Demo\"}"),
            mcp_pend.preview_lines.clone(),
            false,
            Some("external_mcp_127.0.0.1"),
        )
        .expect("stage approval with preview");
        let mut tr = TextRenderer::new();
        let mut bmp = RgbaBitmap::new_transparent(16, 16);
        let hit = render_chalkboard_into(
            &mut bmp,
            &snap,
            &mut tr,
            CHALKBOARD_MIN_W,
            CHALKBOARD_MIN_H,
            1.0,
            UiLang::Ko,
            false,
        );
        let r1 = hit.approve_once.expect("approve_once rect");
        let r2 = hit.approve_always.expect("approve_always rect");
        let r3 = hit.reject.expect("reject rect");
        assert!(r1.x + r1.w <= r2.x);
        assert!(r2.x + r2.w <= r3.x);
        assert!(r3.y + r3.h < hit.presets[0].1.y);
        assert_eq!(
            hit.hit_test((r1.x + 10.0) as f64, (r1.y + 10.0) as f64),
            ChalkboardClickAction::ApproveOnce
        );

        // 5. Balloon inspect script and Markdown export must stay zero-scroll and secret-free
        let inspect_sc = build_approval_inspect_balloon_script(&snap, UiLang::Ko);
        assert!(inspect_sc.contains("HIGH"));
        assert!(!inspect_sc.contains(&syn_tok));
        assert!(!inspect_sc.contains("]\\n\\q["));
        assert!(!inspect_sc.contains('\u{2715}'));
        let md = export_mission_markdown(&snap, UiLang::Ko);
        assert!(md.contains("Pending Approval & Risk Preview"));
        assert!(md.contains("```diff"));
        assert!(!md.contains(&syn_tok));

        let _ = cancel_active_mission(UiLang::Ko);
        let _ = fs::remove_dir_all(&dir);
    }
}
