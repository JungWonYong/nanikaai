//! Sentinel Autonomy Budget & Scoped Session Trust Lease (`SPEC-AGT-10`).
//!
//! 100% Safe Rust, zero external crates, zero network calls (`< 10ms` offline SLA).
//! Bridges the gap between repetitive 1-click approvals (Approval Fatigue) and
//! permanent Always-Allow rules by granting strictly time-boxed (`1..=120 min`)
//! and quota-boxed (`1..=30 ops`) temporary trust leases for `Low` or `Low+Medium`
//! local actions while enforcing a **Hard Circuit Breaker** that ALWAYS requires
//! manual Chalkboard approval for `High` risk, `ExternalCall`, or sensitive paths.

use crate::agent_secretary::{redact_agent_secrets, ApprovalRiskLevel, StepPermission};
use crate::i18n::UiLang;
use chrono::{Duration, Local, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub const BUDGET_FILE: &str = "agent_budget.json";
pub const MIN_BUDGET_MINUTES: u32 = 1;
pub const MAX_BUDGET_MINUTES: u32 = 120;
pub const MIN_BUDGET_OPS: u32 = 1;
pub const MAX_BUDGET_OPS: u32 = 30;
pub const MAX_BUDGET_EVENTS: usize = 24;

/// Compile-time ceiling for Autonomy Budget scope: `High` risk is structurally unrepresentable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetMaxRisk {
    Low,
    Medium,
}

impl BudgetMaxRisk {
    pub fn as_str(self) -> &'static str {
        match self {
            BudgetMaxRisk::Low => "low",
            BudgetMaxRisk::Medium => "medium",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "low" | "l" | "safe" | "low_only" => Ok(BudgetMaxRisk::Low),
            "medium" | "med" | "m" | "low_med" | "low+med" | "standard" => {
                Ok(BudgetMaxRisk::Medium)
            }
            "high" | "h" | "all" | "any" | "external" => Err(
                "Hard Circuit Breaker: 'high' risk / external calls can NEVER be covered by an Autonomy Budget. Use 'low' or 'medium'."
                    .to_string(),
            ),
            other => Err(format!(
                "Unsupported max_risk '{other}'. Use 'low' or 'medium' (high is always blocked by Hard Circuit Breaker)."
            )),
        }
    }

    pub fn badge(self, lang: UiLang) -> &'static str {
        match (self, lang) {
            (BudgetMaxRisk::Low, UiLang::Ko) => "LOW 전용",
            (BudgetMaxRisk::Low, UiLang::Ja) => "LOW専用",
            (BudgetMaxRisk::Low, UiLang::En) => "LOW ONLY",
            (BudgetMaxRisk::Medium, UiLang::Ko) => "LOW+MED",
            (BudgetMaxRisk::Medium, UiLang::Ja) => "LOW+MED",
            (BudgetMaxRisk::Medium, UiLang::En) => "LOW+MED",
        }
    }

    pub fn allows(self, risk: ApprovalRiskLevel) -> bool {
        match (self, risk) {
            (_, ApprovalRiskLevel::High) => false,
            (BudgetMaxRisk::Low, ApprovalRiskLevel::Low) => true,
            (BudgetMaxRisk::Low, ApprovalRiskLevel::Medium) => false,
            (BudgetMaxRisk::Medium, ApprovalRiskLevel::Low | ApprovalRiskLevel::Medium) => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetPreset {
    QuickSafe,
    WorkSession,
    DeepFocus,
}

impl BudgetPreset {
    pub const ALL: [BudgetPreset; 3] = [
        BudgetPreset::QuickSafe,
        BudgetPreset::WorkSession,
        BudgetPreset::DeepFocus,
    ];

    pub fn id(self) -> &'static str {
        match self {
            BudgetPreset::QuickSafe => "quick_safe",
            BudgetPreset::WorkSession => "work_session",
            BudgetPreset::DeepFocus => "deep_focus",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "quick_safe" | "safe" | "low" | "15m" | "quick" => Some(BudgetPreset::QuickSafe),
            "work_session" | "work" | "med" | "medium" | "30m" | "standard" => {
                Some(BudgetPreset::WorkSession)
            }
            "deep_focus" | "focus" | "deep" | "60m" | "long" => Some(BudgetPreset::DeepFocus),
            _ => None,
        }
    }

    pub fn spec(self) -> (BudgetMaxRisk, u32, u32) {
        match self {
            BudgetPreset::QuickSafe => (BudgetMaxRisk::Low, 15, 5),
            BudgetPreset::WorkSession => (BudgetMaxRisk::Medium, 30, 10),
            BudgetPreset::DeepFocus => (BudgetMaxRisk::Medium, 60, 15),
        }
    }

    pub fn label(self, lang: UiLang) -> &'static str {
        match (self, lang) {
            (BudgetPreset::QuickSafe, UiLang::Ko) => "안전 15분·5회 (LOW)",
            (BudgetPreset::QuickSafe, UiLang::Ja) => "安全 15分・5回 (LOW)",
            (BudgetPreset::QuickSafe, UiLang::En) => "Safe 15m · 5 ops (LOW)",
            (BudgetPreset::WorkSession, UiLang::Ko) => "작업 30분·10회 (LOW+MED)",
            (BudgetPreset::WorkSession, UiLang::Ja) => "作業 30分・10回 (LOW+MED)",
            (BudgetPreset::WorkSession, UiLang::En) => "Work 30m · 10 ops (L+M)",
            (BudgetPreset::DeepFocus, UiLang::Ko) => "집중 60분·15회 (LOW+MED)",
            (BudgetPreset::DeepFocus, UiLang::Ja) => "集中 60分・15回 (LOW+MED)",
            (BudgetPreset::DeepFocus, UiLang::En) => "Focus 60m · 15 ops (L+M)",
        }
    }

    pub fn short_button(self, lang: UiLang) -> &'static str {
        match (self, lang) {
            (BudgetPreset::QuickSafe, UiLang::Ko) => "🛡 15분·5회 LOW",
            (BudgetPreset::QuickSafe, UiLang::Ja) => "🛡 15分・5回 LOW",
            (BudgetPreset::QuickSafe, UiLang::En) => "🛡 15m·5 LOW",
            (BudgetPreset::WorkSession, UiLang::Ko) => "⚡ 30분·10회 L+M",
            (BudgetPreset::WorkSession, UiLang::Ja) => "⚡ 30分・10回 L+M",
            (BudgetPreset::WorkSession, UiLang::En) => "⚡ 30m·10 L+M",
            (BudgetPreset::DeepFocus, UiLang::Ko) => "🌙 60분·15회 L+M",
            (BudgetPreset::DeepFocus, UiLang::Ja) => "🌙 60分・15回 L+M",
            (BudgetPreset::DeepFocus, UiLang::En) => "🌙 60m·15 L+M",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetEventKind {
    Granted,
    AutoApproved,
    CircuitBreakerBlocked,
    Exhausted,
    Expired,
    Revoked,
}

impl BudgetEventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            BudgetEventKind::Granted => "granted",
            BudgetEventKind::AutoApproved => "auto_approved",
            BudgetEventKind::CircuitBreakerBlocked => "circuit_breaker",
            BudgetEventKind::Exhausted => "exhausted",
            BudgetEventKind::Expired => "expired",
            BudgetEventKind::Revoked => "revoked",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BudgetEvent {
    pub timestamp: String,
    pub kind: BudgetEventKind,
    pub action_key: String,
    pub risk_level: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BudgetLease {
    pub id: String,
    pub active: bool,
    #[serde(default)]
    pub preset_id: Option<String>,
    pub label: String,
    pub max_risk: BudgetMaxRisk,
    pub max_ops: u32,
    pub used_ops: u32,
    pub duration_mins: u32,
    pub granted_at: String,
    pub granted_epoch_secs: i64,
    pub expires_at_label: String,
    pub expires_epoch_secs: i64,
    #[serde(default)]
    pub auto_approved_count: u32,
    #[serde(default)]
    pub circuit_breaker_blocks: u32,
    #[serde(default)]
    pub status_reason: String,
}

impl BudgetLease {
    pub fn remaining_ops(&self) -> u32 {
        self.max_ops.saturating_sub(self.used_ops)
    }

    pub fn remaining_secs_at(&self, now_epoch: i64) -> u64 {
        if !self.active {
            return 0;
        }
        self.expires_epoch_secs.saturating_sub(now_epoch).max(0) as u64
    }

    pub fn is_live_at(&self, now_epoch: i64) -> bool {
        self.active && self.remaining_ops() > 0 && now_epoch < self.expires_epoch_secs
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct BudgetStore {
    #[serde(default)]
    pub lease: Option<BudgetLease>,
    #[serde(default)]
    pub events: Vec<BudgetEvent>,
    #[serde(default)]
    pub total_auto_approved_lifetime: u64,
    #[serde(default)]
    pub total_circuit_breaker_blocks_lifetime: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct BudgetSnapshot {
    pub active: bool,
    pub remaining_ops: u32,
    pub max_ops: u32,
    pub used_ops: u32,
    pub remaining_secs: u64,
    pub duration_mins: u32,
    pub max_risk: Option<BudgetMaxRisk>,
    pub lease: Option<BudgetLease>,
    pub recent_events: Vec<BudgetEvent>,
    pub total_auto_approved_lifetime: u64,
    pub total_circuit_breaker_blocks_lifetime: u64,
    pub status_reason: String,
}

impl BudgetSnapshot {
    pub fn remaining_time_compact(&self, lang: UiLang) -> String {
        if !self.active || self.remaining_secs == 0 {
            return match lang {
                UiLang::Ko => "만료".to_string(),
                UiLang::Ja => "期限切れ".to_string(),
                UiLang::En => "Expired".to_string(),
            };
        }
        let mins = self.remaining_secs / 60;
        let secs = self.remaining_secs % 60;
        if mins > 0 {
            match lang {
                UiLang::Ko => format!("{mins}분 {secs:02}초"),
                UiLang::Ja => format!("{mins}分{secs:02}秒"),
                UiLang::En => format!("{mins}m {secs:02}s"),
            }
        } else {
            match lang {
                UiLang::Ko => format!("{secs}초"),
                UiLang::Ja => format!("{secs}秒"),
                UiLang::En => format!("{secs}s"),
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BudgetEvalDecision {
    AutoApproved {
        lease_id: String,
        remaining_ops: u32,
        max_ops: u32,
        remaining_secs: u64,
        max_risk: BudgetMaxRisk,
    },
    CircuitBreakerBlocked {
        reason: String,
    },
    NotCoveredByScope {
        reason: String,
    },
    Inactive {
        reason: String,
    },
}

fn now_epoch_secs() -> i64 {
    Local::now().timestamp()
}

fn now_stamp() -> String {
    Local::now().format("%H:%M:%S").to_string()
}

fn epoch_to_hhmm(epoch_secs: i64) -> String {
    Local
        .timestamp_opt(epoch_secs, 0)
        .single()
        .map(|dt| dt.format("%H:%M").to_string())
        .unwrap_or_else(|| "--:--".to_string())
}

pub fn sanitize_budget_text(raw: &str, max_chars: usize) -> String {
    let redacted = redact_agent_secrets(raw);
    let cleaned: String = redacted
        .chars()
        .filter(|&c| c != '\\' && c != '\r' && c != '\n' && !c.is_control())
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        collapsed
    } else {
        let mut out: String = collapsed
            .chars()
            .take(max_chars.saturating_sub(1))
            .collect();
        out.push('…');
        out
    }
}

/// Hard Circuit Breaker: ALWAYS rejects auto-approval for High risk, ExternalCall, or sensitive paths/ops.
pub fn detect_hard_circuit_breaker_reason(
    action_key: &str,
    permission: StepPermission,
    risk_level: ApprovalRiskLevel,
    target_scope: &str,
    summary: &str,
) -> Option<String> {
    if risk_level == ApprovalRiskLevel::High {
        return Some("High-risk action blocked by Hard Circuit Breaker".to_string());
    }
    if permission == StepPermission::ExternalCall {
        return Some("ExternalCall blocked by Hard Circuit Breaker".to_string());
    }
    let key_l = action_key.to_ascii_lowercase();
    let scope_l = target_scope.to_ascii_lowercase();
    let sum_l = summary.to_ascii_lowercase();
    const SENSITIVE_MARKERS: &[&str] = &[
        ".ssh",
        ".env",
        "id_rsa",
        "id_ed25519",
        "credentials",
        "keychain",
        "private key",
        "sudo ",
        "rm -rf",
        "delete_all",
        "drop table",
        "mcp_ext:",
        "external",
    ];
    for marker in SENSITIVE_MARKERS {
        if key_l.contains(marker) || scope_l.contains(marker) || sum_l.contains(marker) {
            return Some(format!(
                "Sensitive target '{marker}' blocked by Hard Circuit Breaker"
            ));
        }
    }
    None
}

fn push_event(
    store: &mut BudgetStore,
    kind: BudgetEventKind,
    action_key: &str,
    risk_level: &str,
    detail: &str,
) {
    store.events.insert(
        0,
        BudgetEvent {
            timestamp: now_stamp(),
            kind,
            action_key: sanitize_budget_text(action_key, 36),
            risk_level: sanitize_budget_text(risk_level, 12),
            detail: sanitize_budget_text(detail, 110),
        },
    );
    store.events.truncate(MAX_BUDGET_EVENTS);
}

/// Expire an active lease if `now_epoch >= expires_epoch_secs` or `used_ops >= max_ops`.
/// Returns `true` if state transitioned (so caller should persist).
pub fn refresh_store_expiry_at(store: &mut BudgetStore, now_epoch: i64) -> bool {
    let Some(ref mut lease) = store.lease else {
        return false;
    };
    if !lease.active {
        return false;
    }
    if lease.used_ops >= lease.max_ops {
        lease.active = false;
        lease.status_reason = "exhausted".to_string();
        let id = lease.id.clone();
        push_event(
            store,
            BudgetEventKind::Exhausted,
            &id,
            "none",
            "Quota reached 0 remaining ops (Fail-Closed restored)",
        );
        return true;
    }
    if now_epoch >= lease.expires_epoch_secs {
        lease.active = false;
        lease.status_reason = "expired".to_string();
        let id = lease.id.clone();
        push_event(
            store,
            BudgetEventKind::Expired,
            &id,
            "none",
            "Time lease expired (Fail-Closed restored)",
        );
        return true;
    }
    false
}

pub fn snapshot_from_store_at(store: &BudgetStore, now_epoch: i64) -> BudgetSnapshot {
    if let Some(ref lease) = store.lease {
        let live = lease.is_live_at(now_epoch);
        let remaining_secs = lease.remaining_secs_at(now_epoch);
        let status_reason = if live {
            "active".to_string()
        } else if !lease.active {
            if lease.status_reason.is_empty() {
                "off".to_string()
            } else {
                lease.status_reason.clone()
            }
        } else if lease.remaining_ops() == 0 {
            "exhausted".to_string()
        } else {
            "expired".to_string()
        };
        BudgetSnapshot {
            active: live,
            remaining_ops: if live { lease.remaining_ops() } else { 0 },
            max_ops: lease.max_ops,
            used_ops: lease.used_ops,
            remaining_secs: if live { remaining_secs } else { 0 },
            duration_mins: lease.duration_mins,
            max_risk: if live { Some(lease.max_risk) } else { None },
            lease: Some(lease.clone()),
            recent_events: store.events.iter().take(8).cloned().collect(),
            total_auto_approved_lifetime: store.total_auto_approved_lifetime,
            total_circuit_breaker_blocks_lifetime: store.total_circuit_breaker_blocks_lifetime,
            status_reason,
        }
    } else {
        BudgetSnapshot {
            active: false,
            remaining_ops: 0,
            max_ops: 0,
            used_ops: 0,
            remaining_secs: 0,
            duration_mins: 0,
            max_risk: None,
            lease: None,
            recent_events: store.events.iter().take(8).cloned().collect(),
            total_auto_approved_lifetime: store.total_auto_approved_lifetime,
            total_circuit_breaker_blocks_lifetime: store.total_circuit_breaker_blocks_lifetime,
            status_reason: "off".to_string(),
        }
    }
}

pub fn grant_lease_in_store_at(
    store: &mut BudgetStore,
    seq: u64,
    max_risk: BudgetMaxRisk,
    duration_mins: u32,
    max_ops: u32,
    preset_id: Option<&str>,
    label: Option<&str>,
    now_epoch: i64,
) -> Result<BudgetLease, String> {
    if !(MIN_BUDGET_MINUTES..=MAX_BUDGET_MINUTES).contains(&duration_mins) {
        return Err(format!(
            "duration_mins must be between {MIN_BUDGET_MINUTES} and {MAX_BUDGET_MINUTES} (got {duration_mins})."
        ));
    }
    if !(MIN_BUDGET_OPS..=MAX_BUDGET_OPS).contains(&max_ops) {
        return Err(format!(
            "max_ops must be between {MIN_BUDGET_OPS} and {MAX_BUDGET_OPS} (got {max_ops})."
        ));
    }
    let expires_epoch = now_epoch + i64::from(duration_mins) * 60;
    let id = format!("budget-{seq}");
    let clean_label = label
        .map(|s| sanitize_budget_text(s, 48))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{}m · {} ops ({})", duration_mins, max_ops, max_risk.as_str().to_uppercase()));
    let lease = BudgetLease {
        id: id.clone(),
        active: true,
        preset_id: preset_id.map(|s| sanitize_budget_text(s, 24)),
        label: clean_label.clone(),
        max_risk,
        max_ops,
        used_ops: 0,
        duration_mins,
        granted_at: now_stamp(),
        granted_epoch_secs: now_epoch,
        expires_at_label: epoch_to_hhmm(expires_epoch),
        expires_epoch_secs: expires_epoch,
        auto_approved_count: 0,
        circuit_breaker_blocks: 0,
        status_reason: "active".to_string(),
    };
    store.lease = Some(lease.clone());
    push_event(
        store,
        BudgetEventKind::Granted,
        &id,
        max_risk.as_str(),
        &format!("Granted {clean_label} (expires {})", lease.expires_at_label),
    );
    Ok(lease)
}

pub fn revoke_lease_in_store(store: &mut BudgetStore, reason: &str) -> bool {
    let Some(ref mut lease) = store.lease else {
        return false;
    };
    let was_active = lease.active;
    lease.active = false;
    lease.status_reason = "revoked".to_string();
    let id = lease.id.clone();
    let clean_reason = sanitize_budget_text(reason, 80);
    push_event(
        store,
        BudgetEventKind::Revoked,
        &id,
        "none",
        if clean_reason.is_empty() {
            "Revoked immediately by user (Fail-Closed restored)"
        } else {
            &clean_reason
        },
    );
    was_active
}

/// Evaluate an action against the active Autonomy Budget at `now_epoch`.
/// If `consume == true` and covered, decrements the quota atomically and auto-closes at 0.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_in_store_at(
    store: &mut BudgetStore,
    action_key: &str,
    permission: StepPermission,
    risk_level: ApprovalRiskLevel,
    target_scope: &str,
    summary: &str,
    consume: bool,
    now_epoch: i64,
) -> BudgetEvalDecision {
    refresh_store_expiry_at(store, now_epoch);

    let live_now = store
        .lease
        .as_ref()
        .is_some_and(|l| l.is_live_at(now_epoch));

    if let Some(cb_reason) =
        detect_hard_circuit_breaker_reason(action_key, permission, risk_level, target_scope, summary)
    {
        if live_now && consume {
            if let Some(ref mut lease) = store.lease {
                lease.circuit_breaker_blocks = lease.circuit_breaker_blocks.saturating_add(1);
            }
            store.total_circuit_breaker_blocks_lifetime = store
                .total_circuit_breaker_blocks_lifetime
                .saturating_add(1);
            push_event(
                store,
                BudgetEventKind::CircuitBreakerBlocked,
                action_key,
                risk_level.as_str(),
                &format!("{cb_reason}: {}", sanitize_budget_text(summary, 56)),
            );
        }
        return BudgetEvalDecision::CircuitBreakerBlocked { reason: cb_reason };
    }

    let Some(ref mut lease) = store.lease else {
        return BudgetEvalDecision::Inactive {
            reason: "Autonomy Budget is OFF (Fail-Closed default)".to_string(),
        };
    };
    if !lease.is_live_at(now_epoch) {
        return BudgetEvalDecision::Inactive {
            reason: format!("Autonomy Budget inactive ({})", lease.status_reason),
        };
    }

    if !lease.max_risk.allows(risk_level) {
        return BudgetEvalDecision::NotCoveredByScope {
            reason: format!(
                "Action risk '{}' exceeds active budget scope '{}'",
                risk_level.as_str(),
                lease.max_risk.as_str()
            ),
        };
    }

    let lease_id = lease.id.clone();
    let max_ops = lease.max_ops;
    let max_risk = lease.max_risk;
    let remaining_secs = lease.remaining_secs_at(now_epoch);

    if !consume {
        return BudgetEvalDecision::AutoApproved {
            lease_id,
            remaining_ops: lease.remaining_ops(),
            max_ops,
            remaining_secs,
            max_risk,
        };
    }

    lease.used_ops = lease.used_ops.saturating_add(1);
    lease.auto_approved_count = lease.auto_approved_count.saturating_add(1);
    let remaining_ops = lease.remaining_ops();
    let exhausted = remaining_ops == 0;
    if exhausted {
        lease.active = false;
        lease.status_reason = "exhausted".to_string();
    }
    store.total_auto_approved_lifetime = store.total_auto_approved_lifetime.saturating_add(1);
    push_event(
        store,
        BudgetEventKind::AutoApproved,
        action_key,
        risk_level.as_str(),
        &format!(
            "Auto-approved ({}/{} left): {}",
            remaining_ops,
            max_ops,
            sanitize_budget_text(summary, 52)
        ),
    );
    if exhausted {
        push_event(
            store,
            BudgetEventKind::Exhausted,
            &lease_id,
            "none",
            "Budget quota exhausted (0 remaining, Fail-Closed restored)",
        );
    }

    BudgetEvalDecision::AutoApproved {
        lease_id,
        remaining_ops,
        max_ops,
        remaining_secs,
        max_risk,
    }
}

pub fn load_budget_store_from(dir: &Path) -> BudgetStore {
    let path = dir.join(BUDGET_FILE);
    let Ok(raw) = fs::read_to_string(&path) else {
        return BudgetStore::default();
    };
    let mut store: BudgetStore = serde_json::from_str(&raw).unwrap_or_default();
    let _ = refresh_store_expiry_at(&mut store, now_epoch_secs());
    store
}

pub fn save_budget_store_to(dir: &Path, store: &BudgetStore) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("create budget dir failed: {e}"))?;
    let path = dir.join(BUDGET_FILE);
    let json_text =
        serde_json::to_string_pretty(store).map_err(|e| format!("serialize budget failed: {e}"))?;
    let bytes = json_text.as_bytes();
    if fs::read(&path).ok().as_deref() == Some(bytes) {
        return Ok(());
    }
    let tmp = dir.join(format!(".{BUDGET_FILE}.{}.tmp", std::process::id()));
    fs::write(&tmp, bytes).map_err(|e| format!("write temp budget failed: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, &path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("commit budget file failed: {e}")
    })
}

#[derive(Default)]
struct BudgetRuntime {
    store: BudgetStore,
    storage_dir: Option<PathBuf>,
    seq: u64,
}

impl BudgetRuntime {
    fn persist(&self) {
        if let Some(ref dir) = self.storage_dir {
            let _ = save_budget_store_to(dir, &self.store);
        }
    }
}

fn global_budget_slot() -> &'static Mutex<BudgetRuntime> {
    static SLOT: OnceLock<Mutex<BudgetRuntime>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(BudgetRuntime::default()))
}

pub fn init_global_budget(config_dir: &Path) {
    let mut loaded = load_budget_store_from(config_dir);
    let changed = refresh_store_expiry_at(&mut loaded, now_epoch_secs());
    let mut g = global_budget_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    g.storage_dir = Some(config_dir.to_path_buf());
    g.store = loaded;
    if changed {
        g.persist();
    }
}

pub fn current_global_budget_snapshot() -> BudgetSnapshot {
    let mut g = global_budget_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let now = now_epoch_secs();
    if refresh_store_expiry_at(&mut g.store, now) {
        g.persist();
    }
    snapshot_from_store_at(&g.store, now)
}

pub fn grant_global_budget(
    max_risk: BudgetMaxRisk,
    duration_mins: u32,
    max_ops: u32,
    preset_id: Option<&str>,
    label: Option<&str>,
) -> Result<BudgetSnapshot, String> {
    let mut g = global_budget_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    g.seq = g.seq.saturating_add(1);
    let seq = g.seq;
    let now = now_epoch_secs();
    let _ = grant_lease_in_store_at(
        &mut g.store,
        seq,
        max_risk,
        duration_mins,
        max_ops,
        preset_id,
        label,
        now,
    )?;
    g.persist();
    Ok(snapshot_from_store_at(&g.store, now))
}

pub fn grant_global_budget_preset(preset: BudgetPreset, lang: UiLang) -> BudgetSnapshot {
    let (max_risk, mins, ops) = preset.spec();
    grant_global_budget(
        max_risk,
        mins,
        ops,
        Some(preset.id()),
        Some(preset.label(lang)),
    )
    .unwrap_or_else(|_| current_global_budget_snapshot())
}

pub fn revoke_global_budget(reason: &str) -> BudgetSnapshot {
    let mut g = global_budget_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let _ = revoke_lease_in_store(&mut g.store, reason);
    g.persist();
    snapshot_from_store_at(&g.store, now_epoch_secs())
}

/// Evaluate (without consuming quota) whether an action would be auto-approved under the active lease.
pub fn check_global_budget(
    action_key: &str,
    permission: StepPermission,
    risk_level: ApprovalRiskLevel,
    target_scope: &str,
    summary: &str,
) -> BudgetEvalDecision {
    let mut g = global_budget_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let now = now_epoch_secs();
    if refresh_store_expiry_at(&mut g.store, now) {
        g.persist();
    }
    evaluate_in_store_at(
        &mut g.store,
        action_key,
        permission,
        risk_level,
        target_scope,
        summary,
        false,
        now,
    )
}

/// Evaluate and atomically consume 1 quota unit if covered by the active lease.
/// High risk / ExternalCall / sensitive targets ALWAYS trip the Hard Circuit Breaker.
pub fn try_consume_global_budget(
    action_key: &str,
    permission: StepPermission,
    risk_level: ApprovalRiskLevel,
    target_scope: &str,
    summary: &str,
) -> BudgetEvalDecision {
    let mut g = global_budget_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let now = now_epoch_secs();
    let dec = evaluate_in_store_at(
        &mut g.store,
        action_key,
        permission,
        risk_level,
        target_scope,
        summary,
        true,
        now,
    );
    if matches!(
        dec,
        BudgetEvalDecision::AutoApproved { .. } | BudgetEvalDecision::CircuitBreakerBlocked { .. }
    ) {
        g.persist();
    }
    dec
}

/// Deterministic in-memory demo snapshot for visual smoke proof (`proof-chalkboard-budget-ko.png`).
pub fn demo_active_budget_snapshot(lang: UiLang) -> BudgetSnapshot {
    let now = Local::now();
    let granted_epoch = (now - Duration::minutes(6)).timestamp();
    let expires_epoch = (now + Duration::minutes(24)).timestamp();
    let lease = BudgetLease {
        id: "budget-demo".to_string(),
        active: true,
        preset_id: Some(BudgetPreset::WorkSession.id().to_string()),
        label: BudgetPreset::WorkSession.label(lang).to_string(),
        max_risk: BudgetMaxRisk::Medium,
        max_ops: 10,
        used_ops: 3,
        duration_mins: 30,
        granted_at: (now - Duration::minutes(6)).format("%H:%M:%S").to_string(),
        granted_epoch_secs: granted_epoch,
        expires_at_label: epoch_to_hhmm(expires_epoch),
        expires_epoch_secs: expires_epoch,
        auto_approved_count: 3,
        circuit_breaker_blocks: 1,
        status_reason: "active".to_string(),
    };
    let events = vec![
        BudgetEvent {
            timestamp: (now - Duration::minutes(1)).format("%H:%M:%S").to_string(),
            kind: BudgetEventKind::CircuitBreakerBlocked,
            action_key: "mcp_ext:deploy".to_string(),
            risk_level: "high".to_string(),
            detail: match lang {
                UiLang::Ko => "하드 서킷 브레이커 차단 -> 수동 칠판 승인 전환".to_string(),
                UiLang::Ja => "ハードサーキット遮断 -> 手動黒板承認へ移行".to_string(),
                UiLang::En => "Hard Circuit Breaker -> escalated to manual approval".to_string(),
            },
        },
        BudgetEvent {
            timestamp: (now - Duration::minutes(3)).format("%H:%M:%S").to_string(),
            kind: BudgetEventKind::AutoApproved,
            action_key: "diary_sync".to_string(),
            risk_level: "medium".to_string(),
            detail: match lang {
                UiLang::Ko => "자동 승인 (7/10 남음): 아침 우선순위 작업 일기 반영".to_string(),
                UiLang::Ja => "自動承認 (残り7/10): 朝の優先項目を作業日記へ反映".to_string(),
                UiLang::En => "Auto-approved (7/10 left): Save priorities to Task Diary".to_string(),
            },
        },
        BudgetEvent {
            timestamp: (now - Duration::minutes(6)).format("%H:%M:%S").to_string(),
            kind: BudgetEventKind::Granted,
            action_key: "budget-demo".to_string(),
            risk_level: "medium".to_string(),
            detail: match lang {
                UiLang::Ko => "작업 세션 30분·10회 리스 활성화 (LOW+MED)".to_string(),
                UiLang::Ja => "作業セッション30分・10回リース有効化 (LOW+MED)".to_string(),
                UiLang::En => "Work Session 30m · 10 ops lease activated (LOW+MED)".to_string(),
            },
        },
    ];
    BudgetSnapshot {
        active: true,
        remaining_ops: 7,
        max_ops: 10,
        used_ops: 3,
        remaining_secs: 24 * 60,
        duration_mins: 30,
        max_risk: Some(BudgetMaxRisk::Medium),
        lease: Some(lease),
        recent_events: events,
        total_auto_approved_lifetime: 12,
        total_circuit_breaker_blocks_lifetime: 2,
        status_reason: "active".to_string(),
    }
}

/// Non-scrolling Balloon Hub script (`<= 4` choices, single-line `<= 22` CJK chars,
/// zero `\n` between `\q[...]` tags, zero nested `[`/`]`, uses `×` not `✕`/`✗`).
pub fn build_budget_hub_script(snap: &BudgetSnapshot, lang: UiLang) -> String {
    if snap.active {
        let risk_b = snap
            .max_risk
            .map(|r| r.badge(lang))
            .unwrap_or("LOW");
        let rem_t = snap.remaining_time_compact(lang);
        let cb = snap
            .lease
            .as_ref()
            .map(|l| l.circuit_breaker_blocks)
            .unwrap_or(0);
        match lang {
            UiLang::Ko => format!(
                "\\0\\s[0]⏱ Sentinel 자율성 버짓 활성 ({risk_b})\\n남은 횟수 {}/{}회 · 잔여 {rem_t} · 고위험 차단 {cb}건\\nHIGH·외부호출은 항상 수동 승인을 거칩니다.\\n\\q[📋 칠판 버짓 열기,__budget_open_board]\\q[⚡ 작업 30분 10회 갱신,__budget_preset_work]\\q[× 일시 신뢰 즉시 철회,__budget_revoke]\\e",
                snap.remaining_ops, snap.max_ops
            ),
            UiLang::Ja => format!(
                "\\0\\s[0]⏱ Sentinel 自律性バジェット有効 ({risk_b})\\n残り {}/{}回・残時間 {rem_t}・高リスク遮断 {cb}件\\nHIGH・外部呼出は常に手動承認を強制します。\\n\\q[📋 黒板バジェットを開く,__budget_open_board]\\q[⚡ 作業 30分 10回更新,__budget_preset_work]\\q[× 一時信頼を即時撤回,__budget_revoke]\\e",
                snap.remaining_ops, snap.max_ops
            ),
            UiLang::En => format!(
                "\\0\\s[0]⏱ Sentinel Autonomy Budget ACTIVE ({risk_b})\\nLeft {}/{} ops · {rem_t} · Circuit Breaker {cb}\\nHIGH risk & external calls always require manual approval.\\n\\q[📋 Open Chalkboard Budget,__budget_open_board]\\q[⚡ Renew 30m 10 ops,__budget_preset_work]\\q[× Revoke Trust Now,__budget_revoke]\\e",
                snap.remaining_ops, snap.max_ops
            ),
        }
    } else {
        match lang {
            UiLang::Ko => "\\0\\s[0]🛡 Sentinel 자율성 버짓: OFF (안전 잠금)\\n모든 로컬 쓰기·외부 호출은 1클릭 수동 승인 보호 중입니다.\\n시간·횟수 제한 리스로 반복 승인 피로를 줄여보세요.\\n\\q[🛡 안전 15분 5회 LOW,__budget_preset_safe]\\q[⚡ 작업 30분 10회 L+M,__budget_preset_work]\\q[📋 칠판 버짓 설정 열기,__budget_open_board]\\e".to_string(),
            UiLang::Ja => "\\0\\s[0]🛡 Sentinel 自律性バジェット: OFF (安全ロック)\\nすべての書込・外部操作は1クリック手動承認で保護中です。\\n時間・回数制限リースで承認疲れを軽減できます。\\n\\q[🛡 安全 15分 5回 LOW,__budget_preset_safe]\\q[⚡ 作業 30分 10回 L+M,__budget_preset_work]\\q[📋 黒板バジェットを開く,__budget_open_board]\\e".to_string(),
            UiLang::En => "\\0\\s[0]🛡 Sentinel Autonomy Budget: OFF (Fail-Closed)\\nAll write & external ops require 1-click manual approval.\\nGrant a time & quota lease to cut approval fatigue.\\n\\q[🛡 Safe 15m 5 ops LOW,__budget_preset_safe]\\q[⚡ Work 30m 10 ops L+M,__budget_preset_work]\\q[📋 Open Chalkboard Budget,__budget_open_board]\\e".to_string(),
        }
    }
}

pub fn export_budget_markdown(snap: &BudgetSnapshot, lang: UiLang) -> String {
    let mut out = String::new();
    let title = match lang {
        UiLang::Ko => "# NanikaAi Sentinel 자율성 버짓 상태",
        UiLang::Ja => "# NanikaAi Sentinel 自律性バジェット状態",
        UiLang::En => "# NanikaAi Sentinel Autonomy Budget Status",
    };
    out.push_str(title);
    out.push_str("\n\n");
    if snap.active {
        let risk = snap.max_risk.map(|r| r.badge(lang)).unwrap_or("LOW");
        out.push_str(&format!(
            "- Status: **ACTIVE** (`{risk}`)\n- Remaining Quota: `{}/{}` ops\n- Remaining Time: `{}`\n- Hard Circuit Breaker: **ALWAYS ENFORCED** (High risk / ExternalCall / sensitive paths)\n",
            snap.remaining_ops,
            snap.max_ops,
            snap.remaining_time_compact(lang)
        ));
    } else {
        out.push_str(&format!(
            "- Status: **OFF (Fail-Closed)** (`{}`)\n- Hard Circuit Breaker: **ALWAYS ENFORCED**\n",
            snap.status_reason
        ));
    }
    out.push_str(&format!(
        "- Lifetime Auto-Approved: `{}` · Lifetime Circuit Breaker Blocks: `{}`\n",
        snap.total_auto_approved_lifetime, snap.total_circuit_breaker_blocks_lifetime
    ));
    if !snap.recent_events.is_empty() {
        out.push_str("\n## Recent Budget Events\n");
        for ev in snap.recent_events.iter().take(6) {
            out.push_str(&format!(
                "- `{}` [{}] `{}` ({}) — {}\n",
                ev.timestamp,
                ev.kind.as_str(),
                ev.action_key,
                ev.risk_level,
                redact_agent_secrets(&ev.detail)
            ));
        }
    }
    out
}

pub fn budget_snapshot_json(snap: &BudgetSnapshot, lang: UiLang) -> Value {
    let presets: Vec<Value> = BudgetPreset::ALL
        .iter()
        .map(|p| {
            let (risk, mins, ops) = p.spec();
            json!({
                "id": p.id(),
                "label": p.label(lang),
                "max_risk": risk.as_str(),
                "duration_mins": mins,
                "max_ops": ops,
            })
        })
        .collect();
    json!({
        "ok": true,
        "active": snap.active,
        "status_reason": snap.status_reason,
        "max_risk": snap.max_risk.map(|r| r.as_str()),
        "remaining_ops": snap.remaining_ops,
        "used_ops": snap.used_ops,
        "max_ops": snap.max_ops,
        "remaining_secs": snap.remaining_secs,
        "remaining_time_label": snap.remaining_time_compact(lang),
        "duration_mins": snap.duration_mins,
        "hard_circuit_breaker": {
            "enforced": true,
            "always_manual": ["high_risk", "external_call", "sensitive_paths"]
        },
        "limits": {
            "min_minutes": MIN_BUDGET_MINUTES,
            "max_minutes": MAX_BUDGET_MINUTES,
            "min_ops": MIN_BUDGET_OPS,
            "max_ops": MAX_BUDGET_OPS,
            "allowed_max_risks": ["low", "medium"]
        },
        "lease": snap.lease,
        "recent_events": snap.recent_events,
        "lifetime": {
            "auto_approved": snap.total_auto_approved_lifetime,
            "circuit_breaker_blocks": snap.total_circuit_breaker_blocks_lifetime
        },
        "presets": presets
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_defaults_fail_closed_and_rejects_high_risk() {
        let mut store = BudgetStore::default();
        let snap = snapshot_from_store_at(&store, 1_000);
        assert!(!snap.active);
        assert_eq!(snap.status_reason, "off");
        assert!(BudgetMaxRisk::parse("high").is_err());
        assert!(BudgetMaxRisk::parse("external").is_err());
        assert_eq!(BudgetMaxRisk::parse("low").unwrap(), BudgetMaxRisk::Low);
        assert_eq!(
            BudgetMaxRisk::parse("medium").unwrap(),
            BudgetMaxRisk::Medium
        );

        let dec = evaluate_in_store_at(
            &mut store,
            "diary_sync",
            StepPermission::WriteLocal,
            ApprovalRiskLevel::Low,
            "local",
            "Save diary",
            true,
            1_000,
        );
        assert!(matches!(dec, BudgetEvalDecision::Inactive { .. }));
    }

    #[test]
    fn budget_grant_consume_circuit_breaker_expiry_and_revoke() {
        let mut store = BudgetStore::default();
        let lease = grant_lease_in_store_at(
            &mut store,
            1,
            BudgetMaxRisk::Medium,
            15,
            2,
            Some("work_session"),
            Some("Work 15m · 2 ops"),
            10_000,
        )
        .expect("grant must succeed");
        assert!(lease.active);
        assert_eq!(lease.expires_epoch_secs, 10_900);

        // 1) Medium local write -> AutoApproved (1/2 remaining)
        let d1 = evaluate_in_store_at(
            &mut store,
            "diary_sync",
            StepPermission::WriteLocal,
            ApprovalRiskLevel::Medium,
            "local",
            "Save diary",
            true,
            10_010,
        );
        assert!(matches!(
            d1,
            BudgetEvalDecision::AutoApproved {
                remaining_ops: 1,
                max_ops: 2,
                ..
            }
        ));

        // 2) High risk -> Hard Circuit Breaker blocks & does NOT consume quota!
        let d_high = evaluate_in_store_at(
            &mut store,
            "deploy_prod",
            StepPermission::WriteLocal,
            ApprovalRiskLevel::High,
            "local",
            "Drop prod",
            true,
            10_020,
        );
        assert!(matches!(
            d_high,
            BudgetEvalDecision::CircuitBreakerBlocked { .. }
        ));
        assert_eq!(store.lease.as_ref().unwrap().remaining_ops(), 1);
        assert_eq!(store.lease.as_ref().unwrap().circuit_breaker_blocks, 1);

        // 3) ExternalCall or sensitive path -> Hard Circuit Breaker blocks even if risk is Medium!
        let d_ext = evaluate_in_store_at(
            &mut store,
            "mcp_ext:write",
            StepPermission::ExternalCall,
            ApprovalRiskLevel::Medium,
            "external",
            "External call",
            true,
            10_025,
        );
        assert!(matches!(
            d_ext,
            BudgetEvalDecision::CircuitBreakerBlocked { .. }
        ));
        let d_ssh = evaluate_in_store_at(
            &mut store,
            "file_move",
            StepPermission::WriteLocal,
            ApprovalRiskLevel::Low,
            "~/.ssh/config",
            "Touch ssh config",
            true,
            10_026,
        );
        assert!(matches!(
            d_ssh,
            BudgetEvalDecision::CircuitBreakerBlocked { .. }
        ));

        // 4) Second local write exhausts quota -> Fail-Closed restored automatically
        let d2 = evaluate_in_store_at(
            &mut store,
            "quick_capture",
            StepPermission::WriteLocal,
            ApprovalRiskLevel::Low,
            "local",
            "Save memo",
            true,
            10_030,
        );
        assert!(matches!(
            d2,
            BudgetEvalDecision::AutoApproved {
                remaining_ops: 0,
                ..
            }
        ));
        assert!(!store.lease.as_ref().unwrap().active);
        assert_eq!(store.lease.as_ref().unwrap().status_reason, "exhausted");

        // 5) Re-grant & verify time expiry -> Fail-Closed restored automatically
        let _ = grant_lease_in_store_at(
            &mut store,
            2,
            BudgetMaxRisk::Low,
            5,
            5,
            None,
            None,
            20_000,
        )
        .unwrap();
        // Low-only lease does not cover Medium
        let d_scope = evaluate_in_store_at(
            &mut store,
            "diary_sync",
            StepPermission::WriteLocal,
            ApprovalRiskLevel::Medium,
            "local",
            "Medium write",
            true,
            20_010,
        );
        assert!(matches!(
            d_scope,
            BudgetEvalDecision::NotCoveredByScope { .. }
        ));
        // After 5m (300s) -> expired
        let d_exp = evaluate_in_store_at(
            &mut store,
            "quick_capture",
            StepPermission::WriteLocal,
            ApprovalRiskLevel::Low,
            "local",
            "After expiry",
            true,
            20_301,
        );
        assert!(matches!(d_exp, BudgetEvalDecision::Inactive { .. }));
        assert_eq!(store.lease.as_ref().unwrap().status_reason, "expired");

        // 6) Immediate revoke
        let _ = grant_lease_in_store_at(
            &mut store,
            3,
            BudgetMaxRisk::Medium,
            30,
            10,
            None,
            None,
            30_000,
        )
        .unwrap();
        assert!(revoke_lease_in_store(&mut store, "Manual emergency stop"));
        assert!(!snapshot_from_store_at(&store, 30_005).active);
        assert_eq!(store.lease.as_ref().unwrap().status_reason, "revoked");
    }

    #[test]
    fn budget_hub_script_obeys_balloon_safety_rules() {
        for lang in [UiLang::Ko, UiLang::Ja, UiLang::En] {
            let off_script = build_budget_hub_script(&BudgetSnapshot::default(), lang);
            let on_script = build_budget_hub_script(&demo_active_budget_snapshot(lang), lang);
            for sc in [off_script, on_script] {
                assert!(!sc.contains('✕'), "forbidden U+2715 in {sc}");
                assert!(!sc.contains('✗'), "forbidden U+2717 in {sc}");
                assert!(!sc.contains("]\\n\\q["), "newline between choice tags in {sc}");
                let q_cnt = sc.matches("\\q[").count();
                assert!((1..=4).contains(&q_cnt), "choice count {q_cnt} out of 1..=4");
            }
        }
    }
}
