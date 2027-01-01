//! Chalkboard Multi-Step Preflight Plan Editor & Per-Step Toggle (`SPEC-AGT-09`).
//!
//! 100% Safe Rust, zero external crates, zero network calls (`< 10ms` offline SLA).
//! Lets users inspect, customize, enable/skip individual steps, and add secret-redacted
//! custom steps to a multi-step delegation mission BEFORE executing it on the Chalkboard.

use crate::agent_secretary::{
    redact_agent_secrets, ApprovalRiskLevel, SecretaryPreset, StepPermission,
};
use crate::i18n::UiLang;
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

pub const MAX_PLAN_STEPS: usize = 8;
pub const PLAN_DRAFT_FILE: &str = "agent_plan_draft.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PreflightStep {
    pub id: usize,
    #[serde(default)]
    pub template_step_id: Option<usize>,
    pub title: String,
    #[serde(default)]
    pub detail: String,
    pub permission: StepPermission,
    pub risk_level: ApprovalRiskLevel,
    pub enabled: bool,
    #[serde(default)]
    pub custom: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PreflightPlan {
    pub id: String,
    #[serde(default)]
    pub preset: Option<SecretaryPreset>,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    pub steps: Vec<PreflightStep>,
}

impl PreflightPlan {
    pub fn total_count(&self) -> usize {
        self.steps.len()
    }

    pub fn enabled_count(&self) -> usize {
        self.steps.iter().filter(|s| s.enabled).count()
    }

    pub fn skipped_count(&self) -> usize {
        self.steps.iter().filter(|s| !s.enabled).count()
    }

    pub fn has_write_or_external_enabled(&self) -> bool {
        self.steps
            .iter()
            .any(|s| s.enabled && s.permission.requires_approval())
    }

    pub fn highest_enabled_risk(&self) -> ApprovalRiskLevel {
        let mut level = ApprovalRiskLevel::Low;
        for step in self.steps.iter().filter(|s| s.enabled) {
            level = match (level, step.risk_level) {
                (_, ApprovalRiskLevel::High) | (ApprovalRiskLevel::High, _) => {
                    ApprovalRiskLevel::High
                }
                (_, ApprovalRiskLevel::Medium) | (ApprovalRiskLevel::Medium, _) => {
                    ApprovalRiskLevel::Medium
                }
                _ => ApprovalRiskLevel::Low,
            };
        }
        level
    }

    pub fn is_template_step_enabled(&self, template_id: usize) -> bool {
        self.steps
            .iter()
            .find(|s| s.template_step_id == Some(template_id))
            .map(|s| s.enabled)
            .unwrap_or(false)
    }

    pub fn custom_steps(&self) -> impl Iterator<Item = &PreflightStep> {
        self.steps.iter().filter(|s| s.custom)
    }
}

fn now_stamp() -> String {
    Local::now().format("%Y-%m-%d %H:%M").to_string()
}

pub fn sanitize_plan_text(raw: &str, max_chars: usize) -> String {
    let redacted = redact_agent_secrets(raw);
    let cleaned: String = redacted
        .chars()
        .filter(|&c| c != '\\' && c != '\r' && c != '\n' && !c.is_control())
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        collapsed
    } else {
        let mut out: String = collapsed.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

pub fn parse_step_permission(raw: Option<&str>) -> Result<StepPermission, String> {
    match raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("read_only") | Some("read") | Some("readonly") => Ok(StepPermission::ReadOnly),
        Some("write_local") | Some("write") | Some("local") => Ok(StepPermission::WriteLocal),
        Some("external_call") | Some("external") | Some("mcp") => Ok(StepPermission::ExternalCall),
        Some(other) => Err(format!(
            "Unsupported permission '{other}'. Use: read_only, write_local, external_call."
        )),
    }
}

pub fn risk_for_permission(permission: StepPermission) -> ApprovalRiskLevel {
    match permission {
        StepPermission::ReadOnly => ApprovalRiskLevel::Low,
        StepPermission::WriteLocal => ApprovalRiskLevel::Medium,
        StepPermission::ExternalCall => ApprovalRiskLevel::High,
    }
}

/// Infer optional `[write]` / `[external]` prefixes on raw custom step labels.
fn parse_custom_step_line(raw: &str) -> (String, StepPermission) {
    let t = raw.trim();
    let lower = t.to_ascii_lowercase();
    if let Some(rest) = lower
        .strip_prefix("[external]")
        .or_else(|| lower.strip_prefix("external:"))
    {
        let start = t.len().saturating_sub(rest.len());
        return (
            sanitize_plan_text(&t[start..], 96),
            StepPermission::ExternalCall,
        );
    }
    if let Some(rest) = lower
        .strip_prefix("[write]")
        .or_else(|| lower.strip_prefix("write:"))
    {
        let start = t.len().saturating_sub(rest.len());
        return (
            sanitize_plan_text(&t[start..], 96),
            StepPermission::WriteLocal,
        );
    }
    if let Some(rest) = lower
        .strip_prefix("[read]")
        .or_else(|| lower.strip_prefix("read:"))
    {
        let start = t.len().saturating_sub(rest.len());
        return (
            sanitize_plan_text(&t[start..], 96),
            StepPermission::ReadOnly,
        );
    }
    (sanitize_plan_text(t, 96), StepPermission::ReadOnly)
}

/// Build a localized interactive preflight checklist for one of the 4 built-in Secretary presets.
pub fn build_preset_preflight_plan(
    preset: SecretaryPreset,
    lang: UiLang,
    seq: u64,
) -> PreflightPlan {
    let now = now_stamp();
    let title = preset.title(lang).to_string();
    let steps = match preset {
        SecretaryPreset::MorningPrep => vec![
            PreflightStep {
                id: 1,
                template_step_id: Some(1),
                title: match lang {
                    UiLang::Ko => "로컬 일정·메모·집중 통계 수집".to_string(),
                    UiLang::Ja => "予定・メモ・集中統計を収集".to_string(),
                    UiLang::En => "Collect schedule, memos & focus stats".to_string(),
                },
                detail: match lang {
                    UiLang::Ko => "로컬 캘린더·포스트잇·포모도로 집계 (쓰기 없음)".to_string(),
                    UiLang::Ja => "ローカル予定・付箋・集中を集計（書込なし）".to_string(),
                    UiLang::En => "Read local calendar, memos & focus stats".to_string(),
                },
                permission: StepPermission::ReadOnly,
                risk_level: ApprovalRiskLevel::Low,
                enabled: true,
                custom: false,
            },
            PreflightStep {
                id: 2,
                template_step_id: Some(2),
                title: match lang {
                    UiLang::Ko => "20-20-20 웰니스 컨디션 점검".to_string(),
                    UiLang::Ja => "20-20-20 ウェルネス状態確認".to_string(),
                    UiLang::En => "Check 20-20-20 wellness streak".to_string(),
                },
                detail: match lang {
                    UiLang::Ko => "눈 휴식·수분·스트레칭 누적 체크".to_string(),
                    UiLang::Ja => "目の休憩・水分・ストレッチ記録確認".to_string(),
                    UiLang::En => "Inspect eye-rest, hydration & stretch streak".to_string(),
                },
                permission: StepPermission::ReadOnly,
                risk_level: ApprovalRiskLevel::Low,
                enabled: true,
                custom: false,
            },
            PreflightStep {
                id: 3,
                template_step_id: Some(3),
                title: match lang {
                    UiLang::Ko => "오늘 우선순위 브리핑 초안 구성".to_string(),
                    UiLang::Ja => "本日の優先ブリーフィング作成".to_string(),
                    UiLang::En => "Draft today's priority briefing".to_string(),
                },
                detail: match lang {
                    UiLang::Ko => "상위 일정·미완료 메모 기반 핵심 목록 생성".to_string(),
                    UiLang::Ja => "予定と未完了メモから優先項目を抽出".to_string(),
                    UiLang::En => "Synthesize prioritized checklist draft".to_string(),
                },
                permission: StepPermission::ReadOnly,
                risk_level: ApprovalRiskLevel::Low,
                enabled: true,
                custom: false,
            },
            PreflightStep {
                id: 4,
                template_step_id: Some(4),
                title: match lang {
                    UiLang::Ko => "오늘 우선순위를 작업 일기에 반영".to_string(),
                    UiLang::Ja => "優先項目を作業日記へ反映".to_string(),
                    UiLang::En => "Save priorities into Task Diary".to_string(),
                },
                detail: match lang {
                    UiLang::Ko => "Sentinel 승인 후 Task Diary 저장 (건너뛰면 읽기 전용 완료)".to_string(),
                    UiLang::Ja => "Sentinel 承認後に作業日記へ保存（スキップ可）".to_string(),
                    UiLang::En => "Writes to Task Diary after Sentinel gate (skippable)".to_string(),
                },
                permission: StepPermission::WriteLocal,
                risk_level: ApprovalRiskLevel::Medium,
                enabled: true,
                custom: false,
            },
        ],
        SecretaryPreset::ClipboardTriage => vec![
            PreflightStep {
                id: 1,
                template_step_id: Some(1),
                title: match lang {
                    UiLang::Ko => "클립보드 텍스트 검사 및 민감정보 마스킹".to_string(),
                    UiLang::Ja => "クリップボード検査・機密情報マスク".to_string(),
                    UiLang::En => "Inspect clipboard & redact secrets".to_string(),
                },
                detail: match lang {
                    UiLang::Ko => "API 키·토큰·비밀키 자동 [REDACTED] 차단".to_string(),
                    UiLang::Ja => "APIキー・秘密鍵を自動 [REDACTED] 保護".to_string(),
                    UiLang::En => "Auto-mask API keys, tokens & secrets".to_string(),
                },
                permission: StepPermission::ReadOnly,
                risk_level: ApprovalRiskLevel::Low,
                enabled: true,
                custom: false,
            },
            PreflightStep {
                id: 2,
                template_step_id: Some(2),
                title: match lang {
                    UiLang::Ko => "할 일·메모 항목 구조화 파싱".to_string(),
                    UiLang::Ja => "タスク・メモ項目を構造化解析".to_string(),
                    UiLang::En => "Parse tasks & memo candidates".to_string(),
                },
                detail: match lang {
                    UiLang::Ko => "오프라인 규칙 기반 다이어리·메모 분류".to_string(),
                    UiLang::Ja => "オフライン規則でタスクとメモへ自動振分".to_string(),
                    UiLang::En => "Deterministic offline task & memo split".to_string(),
                },
                permission: StepPermission::ReadOnly,
                risk_level: ApprovalRiskLevel::Low,
                enabled: true,
                custom: false,
            },
            PreflightStep {
                id: 3,
                template_step_id: Some(3),
                title: match lang {
                    UiLang::Ko => "작업 일기·포스트잇 메모에 저장".to_string(),
                    UiLang::Ja => "作業日記・付箋メモへ保存".to_string(),
                    UiLang::En => "Commit items to Diary & Memos".to_string(),
                },
                detail: match lang {
                    UiLang::Ko => "Sentinel 승인 후 로컬 저장 (건너뛰면 드라이런 분석만 수행)".to_string(),
                    UiLang::Ja => "Sentinel 承認後に保存（スキップ時は分析のみ）".to_string(),
                    UiLang::En => "Writes locally after Sentinel gate (skip = dry-run)".to_string(),
                },
                permission: StepPermission::WriteLocal,
                risk_level: ApprovalRiskLevel::Medium,
                enabled: true,
                custom: false,
            },
        ],
        SecretaryPreset::KnowledgeAudit => vec![
            PreflightStep {
                id: 1,
                template_step_id: Some(1),
                title: match lang {
                    UiLang::Ko => "등록된 로컬 지식 폴더 경로 점검".to_string(),
                    UiLang::Ja => "登録ローカル知識フォルダ確認".to_string(),
                    UiLang::En => "Verify configured knowledge folders".to_string(),
                },
                detail: match lang {
                    UiLang::Ko => "민감 경로 차단 및 폴더 접근성 확인".to_string(),
                    UiLang::Ja => "機密パス遮断とフォルダ到達性を確認".to_string(),
                    UiLang::En => "Check folder list & trust boundaries".to_string(),
                },
                permission: StepPermission::ReadOnly,
                risk_level: ApprovalRiskLevel::Low,
                enabled: true,
                custom: false,
            },
            PreflightStep {
                id: 2,
                template_step_id: Some(2),
                title: match lang {
                    UiLang::Ko => "문서·청크 인덱스 무결성 및 최신화 점검".to_string(),
                    UiLang::Ja => "文書・チャンク索引の鮮度確認".to_string(),
                    UiLang::En => "Audit indexed docs & chunk freshness".to_string(),
                },
                detail: match lang {
                    UiLang::Ko => "BM25 + 2-gram 오프라인 인덱스 점검".to_string(),
                    UiLang::Ja => "BM25 + 2-gram オフライン索引を更新確認".to_string(),
                    UiLang::En => "Refresh offline BM25 + 2-gram index stats".to_string(),
                },
                permission: StepPermission::ReadOnly,
                risk_level: ApprovalRiskLevel::Low,
                enabled: true,
                custom: false,
            },
            PreflightStep {
                id: 3,
                template_step_id: Some(3),
                title: match lang {
                    UiLang::Ko => "읽기 전용 자동 보고 완료".to_string(),
                    UiLang::Ja => "読取専用の自動レポート完了".to_string(),
                    UiLang::En => "Read-only audit report complete".to_string(),
                },
                detail: match lang {
                    UiLang::Ko => "파일 수정 0건 · 칠판 요약 리포트 기록".to_string(),
                    UiLang::Ja => "ファイル変更 0 件・黒板へ要約報告".to_string(),
                    UiLang::En => "Zero writes · summarize to Chalkboard".to_string(),
                },
                permission: StepPermission::ReadOnly,
                risk_level: ApprovalRiskLevel::Low,
                enabled: true,
                custom: false,
            },
        ],
        SecretaryPreset::DailyWrapup => vec![
            PreflightStep {
                id: 1,
                template_step_id: Some(1),
                title: match lang {
                    UiLang::Ko => "오늘 포모도로 집중 시간·연속 기록 집계".to_string(),
                    UiLang::Ja => "本日のポモドーロ集中・連続記録集計".to_string(),
                    UiLang::En => "Aggregate today's Pomodoro focus & streak".to_string(),
                },
                detail: match lang {
                    UiLang::Ko => "오늘 집중 분·세션 수·연속 스트릭 집계".to_string(),
                    UiLang::Ja => "本日の集中分・回数・連続日数を集計".to_string(),
                    UiLang::En => "Collect focus minutes, sessions & streak".to_string(),
                },
                permission: StepPermission::ReadOnly,
                risk_level: ApprovalRiskLevel::Low,
                enabled: true,
                custom: false,
            },
            PreflightStep {
                id: 2,
                template_step_id: Some(2),
                title: match lang {
                    UiLang::Ko => "20-20-20 웰니스 실천 현황 집계".to_string(),
                    UiLang::Ja => "20-20-20 ウェルネス達成数集計".to_string(),
                    UiLang::En => "Aggregate 20-20-20 wellness check-ins".to_string(),
                },
                detail: match lang {
                    UiLang::Ko => "눈 휴식·수분·스트레칭 달성 요약".to_string(),
                    UiLang::Ja => "目休憩・水分・ストレッチ達成数確認".to_string(),
                    UiLang::En => "Summarize eye-rest, water & stretch counts".to_string(),
                },
                permission: StepPermission::ReadOnly,
                risk_level: ApprovalRiskLevel::Low,
                enabled: true,
                custom: false,
            },
            PreflightStep {
                id: 3,
                template_step_id: Some(3),
                title: match lang {
                    UiLang::Ko => "작업 일기 완료율 확인".to_string(),
                    UiLang::Ja => "作業日記の完了率を確認".to_string(),
                    UiLang::En => "Check Task Diary completion rate".to_string(),
                },
                detail: match lang {
                    UiLang::Ko => "오늘 작업 일기 완료/전체 건수 확인".to_string(),
                    UiLang::Ja => "作業日記の完了・総タスク数を確認".to_string(),
                    UiLang::En => "Count completed vs total diary tasks".to_string(),
                },
                permission: StepPermission::ReadOnly,
                risk_level: ApprovalRiskLevel::Low,
                enabled: true,
                custom: false,
            },
            PreflightStep {
                id: 4,
                template_step_id: Some(4),
                title: match lang {
                    UiLang::Ko => "하루 마감 Markdown 리포트 내보내기".to_string(),
                    UiLang::Ja => "1日の締めMarkdownレポート出力".to_string(),
                    UiLang::En => "Export daily wrap-up Markdown report".to_string(),
                },
                detail: match lang {
                    UiLang::Ko => "Sentinel 승인 후 마감 Markdown 복사 (건너뛰면 집계만 표시)".to_string(),
                    UiLang::Ja => "Sentinel 承認後に締めの Markdown を出力（スキップ可）".to_string(),
                    UiLang::En => "Export Markdown after Sentinel gate (skippable)".to_string(),
                },
                permission: StepPermission::WriteLocal,
                risk_level: ApprovalRiskLevel::Medium,
                enabled: true,
                custom: false,
            },
        ],
    };

    PreflightPlan {
        id: format!("plan-{}-{seq}", preset.id()),
        preset: Some(preset),
        title,
        created_at: now.clone(),
        updated_at: now,
        steps,
    }
}

/// Build a custom multi-step preflight plan with automatic secret redaction and Sakura tag sanitization.
pub fn build_custom_preflight_plan(
    title: &str,
    raw_steps: &[String],
    lang: UiLang,
    seq: u64,
) -> Result<PreflightPlan, String> {
    let clean_title = sanitize_plan_text(title, 96);
    if clean_title.is_empty() {
        return Err("Plan title cannot be empty.".to_string());
    }
    let mut steps = Vec::new();
    for raw in raw_steps.iter().take(MAX_PLAN_STEPS) {
        let (st_title, perm) = parse_custom_step_line(raw);
        if st_title.is_empty() {
            continue;
        }
        let next_id = steps.len() + 1;
        steps.push(PreflightStep {
            id: next_id,
            template_step_id: None,
            title: st_title,
            detail: match (perm, lang) {
                (StepPermission::ReadOnly, UiLang::Ko) => "사용자 정의 읽기 단계".to_string(),
                (StepPermission::ReadOnly, UiLang::Ja) => "カスタム読取ステップ".to_string(),
                (StepPermission::ReadOnly, UiLang::En) => "Custom read-only step".to_string(),
                (StepPermission::WriteLocal, UiLang::Ko) => "Sentinel 승인 후 로컬 적용".to_string(),
                (StepPermission::WriteLocal, UiLang::Ja) => "Sentinel 承認後にローカル適用".to_string(),
                (StepPermission::WriteLocal, UiLang::En) => "Local write gated by Sentinel".to_string(),
                (StepPermission::ExternalCall, UiLang::Ko) => "Sentinel 승인 후 외부 연동".to_string(),
                (StepPermission::ExternalCall, UiLang::Ja) => "Sentinel 承認後に外部連携".to_string(),
                (StepPermission::ExternalCall, UiLang::En) => "External call gated by Sentinel".to_string(),
            },
            permission: perm,
            risk_level: risk_for_permission(perm),
            enabled: true,
            custom: true,
        });
    }
    if steps.is_empty() {
        return Err("Provide at least one non-empty step for a custom plan.".to_string());
    }
    let now = now_stamp();
    Ok(PreflightPlan {
        id: format!("plan-custom-{seq}"),
        preset: None,
        title: clean_title,
        created_at: now.clone(),
        updated_at: now,
        steps,
    })
}

pub fn toggle_step(plan: &mut PreflightPlan, step_id: usize) -> Result<bool, String> {
    let step = plan
        .steps
        .iter_mut()
        .find(|s| s.id == step_id)
        .ok_or_else(|| format!("Preflight step #{step_id} not found."))?;
    step.enabled = !step.enabled;
    let now_enabled = step.enabled;
    plan.updated_at = now_stamp();
    Ok(now_enabled)
}

pub fn set_step_enabled(
    plan: &mut PreflightPlan,
    step_id: usize,
    enabled: bool,
) -> Result<(), String> {
    let step = plan
        .steps
        .iter_mut()
        .find(|s| s.id == step_id)
        .ok_or_else(|| format!("Preflight step #{step_id} not found."))?;
    step.enabled = enabled;
    plan.updated_at = now_stamp();
    Ok(())
}

pub fn set_enabled_step_ids(plan: &mut PreflightPlan, enabled_ids: &[usize]) -> Result<(), String> {
    for &id in enabled_ids {
        if !plan.steps.iter().any(|s| s.id == id) {
            return Err(format!("Preflight step #{id} not found."));
        }
    }
    for step in &mut plan.steps {
        step.enabled = enabled_ids.contains(&step.id);
    }
    plan.updated_at = now_stamp();
    Ok(())
}

pub fn select_all_steps(plan: &mut PreflightPlan) {
    for step in &mut plan.steps {
        step.enabled = true;
    }
    plan.updated_at = now_stamp();
}

pub fn add_custom_step(
    plan: &mut PreflightPlan,
    raw_title: &str,
    permission: StepPermission,
    lang: UiLang,
) -> Result<PreflightStep, String> {
    if plan.steps.len() >= MAX_PLAN_STEPS {
        return Err(format!(
            "Maximum {MAX_PLAN_STEPS} steps per preflight plan reached."
        ));
    }
    let clean_title = sanitize_plan_text(raw_title, 96);
    if clean_title.is_empty() {
        return Err("Custom step title cannot be empty.".to_string());
    }
    let next_id = plan.steps.iter().map(|s| s.id).max().unwrap_or(0) + 1;
    let step = PreflightStep {
        id: next_id,
        template_step_id: None,
        title: clean_title,
        detail: match (permission, lang) {
            (StepPermission::ReadOnly, UiLang::Ko) => "사용자 추가 확인 단계".to_string(),
            (StepPermission::ReadOnly, UiLang::Ja) => "ユーザー追加の確認ステップ".to_string(),
            (StepPermission::ReadOnly, UiLang::En) => "User-added check step".to_string(),
            (StepPermission::WriteLocal, UiLang::Ko) => "사용자 추가 로컬 쓰기 (승인 필요)".to_string(),
            (StepPermission::WriteLocal, UiLang::Ja) => "ユーザー追加ローカル書込（要承認）".to_string(),
            (StepPermission::WriteLocal, UiLang::En) => "User-added local write (Sentinel gate)".to_string(),
            (StepPermission::ExternalCall, UiLang::Ko) => "사용자 추가 외부 연동 (고위험 승인)".to_string(),
            (StepPermission::ExternalCall, UiLang::Ja) => "ユーザー追加外部連携（高リスク承認）".to_string(),
            (StepPermission::ExternalCall, UiLang::En) => "User-added external call (High-risk gate)".to_string(),
        },
        permission,
        risk_level: risk_for_permission(permission),
        enabled: true,
        custom: true,
    };
    plan.steps.push(step.clone());
    plan.updated_at = now_stamp();
    Ok(step)
}

pub fn remove_custom_step(plan: &mut PreflightPlan, step_id: usize) -> Result<(), String> {
    let idx = plan
        .steps
        .iter()
        .position(|s| s.id == step_id)
        .ok_or_else(|| format!("Preflight step #{step_id} not found."))?;
    if !plan.steps[idx].custom {
        return Err(format!(
            "Built-in preset step #{step_id} cannot be deleted; toggle it to Skip instead."
        ));
    }
    plan.steps.remove(idx);
    plan.updated_at = now_stamp();
    Ok(())
}

/// Sanitize a plan before persisting to `~/.nanikaai/agent_plan_draft.json`.
fn sanitize_plan_for_disk(src: &PreflightPlan) -> PreflightPlan {
    let mut cloned = src.clone();
    cloned.title = sanitize_plan_text(&cloned.title, 96);
    cloned.steps.truncate(MAX_PLAN_STEPS);
    for s in &mut cloned.steps {
        s.title = sanitize_plan_text(&s.title, 96);
        s.detail = sanitize_plan_text(&s.detail, 120);
    }
    cloned
}

pub fn load_plan_draft_from(dir: &Path) -> Option<PreflightPlan> {
    let path = dir.join(PLAN_DRAFT_FILE);
    let raw = fs::read_to_string(path).ok()?;
    let mut parsed: PreflightPlan = serde_json::from_str(&raw).ok()?;
    if parsed.title.trim().is_empty() || parsed.steps.is_empty() {
        return None;
    }
    parsed.steps.truncate(MAX_PLAN_STEPS);
    Some(sanitize_plan_for_disk(&parsed))
}

pub fn save_plan_draft_to(dir: &Path, plan: Option<&PreflightPlan>) -> Result<(), String> {
    let dst = dir.join(PLAN_DRAFT_FILE);
    let Some(plan) = plan else {
        if dst.exists() {
            let _ = fs::remove_file(&dst);
        }
        return Ok(());
    };
    fs::create_dir_all(dir).map_err(|e| format!("create plan draft dir failed: {e}"))?;
    let clean = sanitize_plan_for_disk(plan);
    let payload = serde_json::to_string_pretty(&clean)
        .map_err(|e| format!("serialize plan draft failed: {e}"))?;
    let bytes = payload.as_bytes();
    if fs::read(&dst).ok().as_deref() == Some(bytes) {
        return Ok(());
    }
    let tmp = dst.with_extension("json.tmp");
    fs::write(&tmp, bytes).map_err(|e| format!("write plan draft tmp failed: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    if fs::rename(&tmp, &dst).is_err() {
        let _ = fs::remove_file(&dst);
        fs::rename(&tmp, &dst).map_err(|e| format!("commit plan draft failed: {e}"))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dst, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub fn export_plan_markdown(plan: &PreflightPlan, lang: UiLang) -> String {
    let hdr = match lang {
        UiLang::Ko => format!("# 위임 프리플라이트 플랜: {}", plan.title),
        UiLang::Ja => format!("# 委任プリフライトプラン: {}", plan.title),
        UiLang::En => format!("# Delegation Preflight Plan: {}", plan.title),
    };
    let mut out = format!(
        "{hdr}\n\n- Enabled: {}/{} (Skipped: {})\n- Highest Risk: {}\n- Updated: {}\n\n## Steps\n",
        plan.enabled_count(),
        plan.total_count(),
        plan.skipped_count(),
        plan.highest_enabled_risk().short_code(),
        plan.updated_at
    );
    for step in &plan.steps {
        let mark = if step.enabled { "x" } else { " " };
        let status_note = if step.enabled { "INCLUDE" } else { "SKIP" };
        out.push_str(&format!(
            "- [{mark}] {}. {} (`{}`, `{}`, `{}`)\n",
            step.id,
            step.title,
            status_note,
            step.permission.badge(lang),
            step.risk_level.short_code()
        ));
    }
    out
}

pub fn plan_presets_json(lang: UiLang) -> Value {
    let list: Vec<Value> = SecretaryPreset::ALL
        .iter()
        .map(|&p| {
            let sample = build_preset_preflight_plan(p, lang, 0);
            json!({
                "id": p.id(),
                "chip": p.chip_label(lang),
                "title": p.title(lang),
                "step_count": sample.steps.len(),
                "has_write_step": sample.has_write_or_external_enabled(),
            })
        })
        .collect();
    json!(list)
}

pub fn plan_status_json(plan: Option<&PreflightPlan>, plan_view: bool, lang: UiLang) -> Value {
    let staged_val = match plan {
        Some(p) => json!({
            "id": p.id,
            "preset": p.preset.map(|pr| pr.id()),
            "title": p.title,
            "created_at": p.created_at,
            "updated_at": p.updated_at,
            "total_steps": p.total_count(),
            "enabled_steps": p.enabled_count(),
            "skipped_steps": p.skipped_count(),
            "can_execute": p.enabled_count() > 0,
            "has_write_or_external_enabled": p.has_write_or_external_enabled(),
            "highest_enabled_risk": p.highest_enabled_risk().as_str(),
            "steps": p.steps.iter().map(|s| json!({
                "id": s.id,
                "template_step_id": s.template_step_id,
                "title": s.title,
                "detail": s.detail,
                "permission": s.permission,
                "permission_label": s.permission.badge(lang),
                "risk_level": s.risk_level.as_str(),
                "risk_code": s.risk_level.short_code(),
                "enabled": s.enabled,
                "custom": s.custom,
            })).collect::<Vec<_>>(),
            "markdown": export_plan_markdown(p, lang),
        }),
        None => Value::Null,
    };
    json!({
        "ok": true,
        "has_staged_plan": plan.is_some(),
        "plan_view": plan_view,
        "max_steps": MAX_PLAN_STEPS,
        "plan": staged_val,
        "presets": plan_presets_json(lang),
    })
}

/// Compact zero-scroll Sakura balloon hub for Preflight Plan Editor (`SPEC-AGT-09`).
/// Strictly ZERO `\n` between `\q[...]` tags, ZERO nested `[`/`]` inside `\q` labels,
/// and ZERO `U+2715`/`U+2717` glyphs.
pub fn build_plan_hub_script(plan: Option<&PreflightPlan>, lang: UiLang) -> String {
    let mut out = String::from("\\_q\\0\\s[5]");
    if let Some(p) = plan {
        let title_short = sanitize_plan_text(&p.title, 30)
            .replace('[', "(")
            .replace(']', ")");
        let step_badges: Vec<String> = p
            .steps
            .iter()
            .take(6)
            .map(|s| {
                let mark = if s.enabled { "✓" } else { "SKIP" };
                let shield = if s.enabled && s.permission.requires_approval() {
                    "🛡"
                } else {
                    ""
                };
                format!("{}:{mark}{shield}", s.id)
            })
            .collect();
        let steps_line = step_badges.join(" · ");
        let first_toggle_step = p
            .steps
            .iter()
            .find(|s| !s.enabled)
            .or_else(|| p.steps.iter().find(|s| s.permission.requires_approval()))
            .or_else(|| p.steps.first());

        match lang {
            UiLang::Ko => {
                out.push_str(&format!(
                    "📝 프리플라이트: {title_short} ({}/{})\\n{steps_line}\\n",
                    p.enabled_count(),
                    p.total_count()
                ));
                if p.enabled_count() > 0 {
                    out.push_str(&format!(
                        "\\q[▶ 선택 실행 ({}/{}),__plan_run__]",
                        p.enabled_count(),
                        p.total_count()
                    ));
                }
                if let Some(st) = first_toggle_step {
                    let act = if st.enabled { "건너뛰기" } else { "포함" };
                    let st_name = sanitize_plan_text(&st.title, 10)
                        .replace('[', "(")
                        .replace(']', ")");
                    out.push_str(&format!(
                        "\\q[⇄ #{} {act}: {st_name},__plan_toggle_{}__]",
                        st.id, st.id
                    ));
                }
                out.push_str("\\q[🖍 칠판 체크리스트 편집,__plan_open_board__]");
                if p.skipped_count() > 0 {
                    out.push_str("\\q[↺ 전체 단계 선택,__plan_select_all__]");
                } else {
                    out.push_str("\\q[× 플랜 취소,__plan_cancel__]");
                }
            }
            UiLang::Ja => {
                out.push_str(&format!(
                    "📝 プリフライト: {title_short} ({}/{})\\n{steps_line}\\n",
                    p.enabled_count(),
                    p.total_count()
                ));
                if p.enabled_count() > 0 {
                    out.push_str(&format!(
                        "\\q[▶ 選択を実行 ({}/{}),__plan_run__]",
                        p.enabled_count(),
                        p.total_count()
                    ));
                }
                if let Some(st) = first_toggle_step {
                    let act = if st.enabled { "スキップ" } else { "含める" };
                    let st_name = sanitize_plan_text(&st.title, 9)
                        .replace('[', "(")
                        .replace(']', ")");
                    out.push_str(&format!(
                        "\\q[⇄ #{} {act}: {st_name},__plan_toggle_{}__]",
                        st.id, st.id
                    ));
                }
                out.push_str("\\q[🖍 黒板チェックリスト編集,__plan_open_board__]");
                if p.skipped_count() > 0 {
                    out.push_str("\\q[↺ 全ステップ選択,__plan_select_all__]");
                } else {
                    out.push_str("\\q[× キャンセル,__plan_cancel__]");
                }
            }
            UiLang::En => {
                out.push_str(&format!(
                    "📝 Preflight: {title_short} ({}/{})\\n{steps_line}\\n",
                    p.enabled_count(),
                    p.total_count()
                ));
                if p.enabled_count() > 0 {
                    out.push_str(&format!(
                        "\\q[▶ Run Selected ({}/{}),__plan_run__]",
                        p.enabled_count(),
                        p.total_count()
                    ));
                }
                if let Some(st) = first_toggle_step {
                    let act = if st.enabled { "Skip" } else { "Include" };
                    let st_name = sanitize_plan_text(&st.title, 12)
                        .replace('[', "(")
                        .replace(']', ")");
                    out.push_str(&format!(
                        "\\q[⇄ {act} #{}: {st_name},__plan_toggle_{}__]",
                        st.id, st.id
                    ));
                }
                out.push_str("\\q[🖍 Open Chalkboard Editor,__plan_open_board__]");
                if p.skipped_count() > 0 {
                    out.push_str("\\q[↺ Select All Steps,__plan_select_all__]");
                } else {
                    out.push_str("\\q[× Cancel Plan,__plan_cancel__]");
                }
            }
        }
    } else {
        match lang {
            UiLang::Ko => {
                out.push_str("📝 작업 칠판 프리플라이트 플랜 편집기\\n실행 전 단계별 체크리스트로 안전하게 위임해 보세요!\\n");
                out.push_str("\\q[☀ 아침 정리 플랜,__plan_stage_morning__]");
                out.push_str("\\q[📥 클립 정리 플랜,__plan_stage_clipboard__]");
                out.push_str("\\q[🌙 하루 마감 플랜,__plan_stage_wrapup__]");
                out.push_str("\\q[🖍 칠판 편집기 열기,__plan_open_board__]");
            }
            UiLang::Ja => {
                out.push_str("📝 作業黒板 プリフライト計画エディタ\\n実行前にステップ毎の選択で安全に委任できます！\\n");
                out.push_str("\\q[☀ 朝の整理プラン,__plan_stage_morning__]");
                out.push_str("\\q[📥 クリップ整理プラン,__plan_stage_clipboard__]");
                out.push_str("\\q[🌙 1日の締めプラン,__plan_stage_wrapup__]");
                out.push_str("\\q[🖍 黒板エディタを開く,__plan_open_board__]");
            }
            UiLang::En => {
                out.push_str("📝 Chalkboard Preflight Plan Editor\\nToggle steps before delegating a mission!\\n");
                out.push_str("\\q[☀ Morning Prep Plan,__plan_stage_morning__]");
                out.push_str("\\q[📥 Clipboard Triage Plan,__plan_stage_clipboard__]");
                out.push_str("\\q[🌙 Daily Wrap-up Plan,__plan_stage_wrapup__]");
                out.push_str("\\q[🖍 Open Chalkboard Editor,__plan_open_board__]");
            }
        }
    }
    out.push_str("\\_q\\e");
    out
}

/// Deterministic in-memory demo preflight plan for `--smoke-test` proof screenshots (`SPEC-AGT-09`).
pub fn demo_preflight_plan(lang: UiLang) -> PreflightPlan {
    let mut plan = build_preset_preflight_plan(SecretaryPreset::MorningPrep, lang, 1);
    let _ = set_step_enabled(&mut plan, 2, false);
    let _ = add_custom_step(
        &mut plan,
        match lang {
            UiLang::Ko => "미확인 위임 알림 인박스 요약 확인",
            UiLang::Ja => "未確認委任インボックス要約を確認",
            UiLang::En => "Review unread Delegation Inbox summary",
        },
        StepPermission::ReadOnly,
        lang,
    );
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_plan_toggle_select_all_and_custom_step_guards() {
        let mut plan = build_preset_preflight_plan(SecretaryPreset::MorningPrep, UiLang::Ko, 1);
        assert_eq!(plan.total_count(), 4);
        assert_eq!(plan.enabled_count(), 4);
        assert_eq!(plan.skipped_count(), 0);
        assert!(plan.has_write_or_external_enabled());
        assert_eq!(plan.highest_enabled_risk(), ApprovalRiskLevel::Medium);

        // Toggle step 4 (WriteLocal) OFF -> ReadOnly Low risk
        assert!(!toggle_step(&mut plan, 4).unwrap());
        assert_eq!(plan.enabled_count(), 3);
        assert_eq!(plan.skipped_count(), 1);
        assert!(!plan.has_write_or_external_enabled());
        assert_eq!(plan.highest_enabled_risk(), ApprovalRiskLevel::Low);

        // Cannot delete built-in step
        assert!(remove_custom_step(&mut plan, 1).is_err());

        // Add custom step with secret token -> must redact
        let fake_tok = ["sk", "-live-secret1234567890abcdef"].concat();
        let added = add_custom_step(
            &mut plan,
            &format!("검토 {fake_tok} \\s[9]\\q[evil,x]"),
            StepPermission::ExternalCall,
            UiLang::Ko,
        )
        .unwrap();
        assert!(added.custom);
        assert!(!added.title.contains(&fake_tok));
        assert!(added.title.contains("[REDACTED]"));
        assert!(!added.title.contains("\\s[9]"));
        assert_eq!(plan.highest_enabled_risk(), ApprovalRiskLevel::High);

        // Remove custom step succeeds
        remove_custom_step(&mut plan, added.id).unwrap();
        assert_eq!(plan.total_count(), 4);

        // Select all restores step 4
        select_all_steps(&mut plan);
        assert_eq!(plan.enabled_count(), 4);
        assert_eq!(plan.skipped_count(), 0);
    }

    #[test]
    fn custom_plan_and_persistence_roundtrip() {
        let tmp = std::env::temp_dir().join(format!(
            "nanikaai_plan_test_{}_{}",
            std::process::id(),
            Local::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = fs::create_dir_all(&tmp);

        let fake_pat = ["ghp", "_1234567890abcdefghijklmnop"].concat();
        let plan = build_custom_preflight_plan(
            &format!("배포 전 점검 {fake_pat}"),
            &[
                "git status 확인".to_string(),
                "[write] CHANGELOG 정리".to_string(),
                "[external] 로컬 MCP 검증".to_string(),
            ],
            UiLang::Ko,
            7,
        )
        .unwrap();
        assert!(!plan.title.contains(&fake_pat));
        assert!(plan.title.contains("[REDACTED]"));
        assert_eq!(plan.steps[0].permission, StepPermission::ReadOnly);
        assert_eq!(plan.steps[1].permission, StepPermission::WriteLocal);
        assert_eq!(plan.steps[2].permission, StepPermission::ExternalCall);

        save_plan_draft_to(&tmp, Some(&plan)).unwrap();
        let loaded = load_plan_draft_from(&tmp).expect("draft should load");
        assert_eq!(loaded.title, plan.title);
        assert_eq!(loaded.steps.len(), 3);

        // Clearing removes file
        save_plan_draft_to(&tmp, None).unwrap();
        assert!(load_plan_draft_from(&tmp).is_none());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn hub_script_has_zero_newlines_between_choices_and_no_forbidden_glyphs() {
        let demo = demo_preflight_plan(UiLang::Ko);
        for sc in [
            build_plan_hub_script(None, UiLang::Ko),
            build_plan_hub_script(Some(&demo), UiLang::Ko),
            build_plan_hub_script(Some(&demo), UiLang::Ja),
            build_plan_hub_script(Some(&demo), UiLang::En),
        ] {
            assert!(!sc.contains('✕'), "forbidden U+2715 glyph in {sc}");
            assert!(!sc.contains('✗'), "forbidden U+2717 glyph in {sc}");
            assert!(
                !sc.contains("]\\n\\q["),
                "newline between \\q tags forbidden in {sc}"
            );
            // Cross-case regression guard: never allow nested '[' inside \q[...] labels or >4 choices (zero-scroll)
            let choices: Vec<&str> = sc.split("\\q[").skip(1).collect();
            assert!(choices.len() <= 4, "zero-scroll cap exceeded ({}): {sc}", choices.len());
            for ch in choices {
                let inner = ch.split(']').next().unwrap_or("");
                assert!(
                    !inner.contains('['),
                    "nested '[' inside \\q[...] causes early SakuraScript truncation: {inner}"
                );
                assert!(
                    inner.contains(",__plan_"),
                    "choice tag must remain intact with id: {inner}"
                );
                let label = inner.split(',').next().unwrap_or("");
                assert!(
                    label.chars().count() <= 26,
                    "single-line choice pill label too long ({}): {label}",
                    label.chars().count()
                );
            }
        }
    }
}
