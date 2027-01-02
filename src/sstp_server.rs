use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use encoding_rs::SHIFT_JIS;
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use crate::agent_engine::AgentReply;
use crate::dialogue_parser::{parse_dialogue, DialogueAction};

pub fn parse_sstp_text(raw_text: &str) -> (String, String) {
    let mut sender = "external".to_string();
    let mut script = String::new();
    for line in raw_text.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let kl = k.trim().to_ascii_lowercase();
        if kl == "sender" {
            sender = v.trim().to_string();
        } else if kl == "script" {
            script = v.trim().to_string();
        }
    }
    (sender, script)
}

pub trait ServerBackend: Send + Sync + 'static {
    fn get_health(&self) -> Value;
    fn get_skins(&self) -> Value;
    fn get_providers(&self) -> Value;
    fn on_speak(&self, script: &str) -> Vec<DialogueAction>;
    fn on_chat(&self, message: &str) -> AgentReply;
    fn on_event(&self, event: &str, detail: &str) -> AgentReply;
    fn on_switch_skin(&self, shell: Option<String>, balloon: Option<String>) -> Result<Value, String>;
    fn on_switch_provider(&self, provider: String, model: Option<String>) -> Result<Value, String>;
    fn get_voices(&self) -> Value {
        json!({"voices": [], "error": "voice configuration not supported"})
    }
    fn on_configure_voice(&self, _req: VoiceConfigReq) -> Result<Value, String> {
        Err("voice configuration not supported".to_string())
    }
    fn get_settings(&self) -> Value {
        json!({"error": "settings configuration not supported"})
    }
    fn get_backlog(&self) -> Value {
        json!({ "count": 0, "entries": [], "pinned_count": 0, "pinned": [] })
    }
    fn on_backlog_action(&self, _req: BacklogActionReq) -> Result<Value, String> {
        Err("backlog actions not supported".to_string())
    }
    fn on_update_settings(&self, _req: SettingsPatchReq) -> Result<Value, String> {
        Err("settings configuration not supported".to_string())
    }
    fn get_memos(&self) -> Value {
        json!({ "count": 0, "memos": [] })
    }
    fn on_memo_action(&self, _req: MemoActionReq) -> Result<Value, String> {
        Err("memos not supported".to_string())
    }
    fn get_calendar(&self) -> Value {
        json!({ "enabled": false, "connected": false, "count": 0, "events": [] })
    }
    fn on_calendar_action(&self, _req: CalendarConfigReq) -> Result<Value, String> {
        Err("calendar not supported".to_string())
    }
    fn get_narration(&self) -> Value {
        let st = crate::narrator::current_narration_status();
        let bookmarks = crate::narrator::list_narration_bookmarks();
        let mut obj = serde_json::to_value(st).unwrap_or_else(|_| json!({ "active": false }));
        if let Some(map) = obj.as_object_mut() {
            map.insert("bookmark_count".to_string(), json!(bookmarks.len()));
            map.insert("bookmarks".to_string(), json!(bookmarks));
        }
        obj
    }
    fn on_narrate_action(&self, _req: NarrateReq) -> Result<Value, String> {
        Err("narration not supported".to_string())
    }
    fn on_kindle_narrate_action(&self, _req: KindleNarrateReq) -> Result<Value, String> {
        Err("kindle narration not supported".to_string())
    }
    fn get_diary(&self) -> Value {
        let d = crate::task_diary::current_diary();
        let (hist_pos, hist_total) = crate::task_diary::diary_history_position();
        json!({
            "title": d.title,
            "updated_at": d.updated_at,
            "progress": d.progress_bar(),
            "completed": d.completed_count(),
            "total": d.tasks.len(),
            "selected_task": d.selected_task,
            "history_position": hist_pos,
            "history_count": hist_total,
            "markdown": crate::task_diary::format_diary_markdown(&d),
            "tasks": d.tasks,
        })
    }
    fn on_diary_action(&self, _req: DiaryActionReq) -> Result<Value, String> {
        Err("diary not supported".to_string())
    }
    fn get_knowledge(&self) -> Value {
        json!({
            "folder_count": 0,
            "folders": [],
            "file_count": 0,
            "chunk_count": 0,
            "indexed_files": []
        })
    }
    fn on_knowledge_action(&self, _req: KnowledgeActionReq) -> Result<Value, String> {
        Err("local knowledge base not supported".to_string())
    }
    fn get_focus(&self) -> Value {
        let summary = crate::focus_stats::current_focus_summary();
        json!({
            "stats": crate::focus_stats::focus_summary_json(&summary),
        })
    }
    fn on_focus_action(&self, _req: FocusActionReq) -> Result<Value, String> {
        Err("focus control not supported".to_string())
    }
    fn on_capture_action(&self, _req: CaptureReq) -> Result<Value, String> {
        Err("quick capture not supported".to_string())
    }
    fn get_briefing(&self) -> Value {
        let dir = crate::config_store::default_user_data_dir();
        let b = crate::morning_briefing::collect_morning_briefing(&dir, crate::i18n::UiLang::En);
        crate::morning_briefing::briefing_to_json(&b)
    }
    fn on_briefing_action(&self, _req: BriefingActionReq) -> Result<Value, String> {
        Err("morning briefing not supported".to_string())
    }
    fn get_ambient(&self) -> Value {
        crate::ambient_sound::ambient_status_json()
    }
    fn on_ambient_action(&self, req: AmbientActionReq) -> Result<Value, String> {
        let act = req.action.trim().to_ascii_lowercase();
        match act.as_str() {
            "" | "status" => Ok(crate::ambient_sound::ambient_status_json()),
            "start" | "play" => {
                let _ = crate::ambient_sound::start_ambient_sound(
                    req.preset.as_deref(),
                    req.volume,
                    req.sync_pomodoro,
                    req.dry_run,
                )?;
                Ok(crate::ambient_sound::ambient_status_json())
            }
            "stop" => {
                let _ = crate::ambient_sound::stop_ambient_sound();
                Ok(crate::ambient_sound::ambient_status_json())
            }
            "toggle" => {
                let st = crate::ambient_sound::current_ambient_status();
                if st.playing {
                    let _ = crate::ambient_sound::stop_ambient_sound();
                } else {
                    let _ = crate::ambient_sound::start_ambient_sound(
                        req.preset.as_deref(),
                        req.volume,
                        req.sync_pomodoro,
                        req.dry_run,
                    )?;
                }
                Ok(crate::ambient_sound::ambient_status_json())
            }
            "set_preset" | "set_volume" | "configure" => {
                if let Some(ref p) = req.preset {
                    if !crate::ambient_sound::is_valid_ambient_preset(p) {
                        return Err(format!(
                            "Invalid ambient preset '{p}' (expected rain|fireplace|brown_noise|lofi_drone)"
                        ));
                    }
                }
                if let Some(v) = req.volume {
                    if !v.is_finite()
                        || !(crate::ambient_sound::MIN_AMBIENT_VOLUME
                            ..=crate::ambient_sound::MAX_AMBIENT_VOLUME)
                            .contains(&v)
                    {
                        return Err(format!(
                            "Invalid ambient volume: must be within {}..={}",
                            crate::ambient_sound::MIN_AMBIENT_VOLUME,
                            crate::ambient_sound::MAX_AMBIENT_VOLUME
                        ));
                    }
                }
                let prev = crate::ambient_sound::current_ambient_status();
                let next_p = req.preset.as_deref().unwrap_or(&prev.preset);
                let next_v = req.volume.unwrap_or(prev.volume);
                let next_s = req.sync_pomodoro.unwrap_or(prev.sync_pomodoro);
                crate::ambient_sound::sync_ambient_preferences(next_p, next_v, next_s);
                if prev.playing {
                    let _ = crate::ambient_sound::start_ambient_sound(
                        Some(next_p),
                        Some(next_v),
                        Some(next_s),
                        req.dry_run || prev.dry_run,
                    )?;
                }
                Ok(crate::ambient_sound::ambient_status_json())
            }
            other => Err(format!(
                "Invalid ambient action '{other}' (expected status|start|stop|toggle|set_preset|set_volume|configure)"
            )),
        }
    }
    fn get_bond(&self) -> Value {
        let dir = crate::config_store::default_user_data_dir();
        let sum = crate::bond_games::get_shell_bond_summary(
            &dir,
            "neo_default",
            crate::i18n::UiLang::En,
        );
        crate::bond_games::bond_summary_json(&sum)
    }
    fn on_bond_action(&self, req: BondActionReq) -> Result<Value, String> {
        let dir = crate::config_store::default_user_data_dir();
        execute_bond_action_with_dir(&dir, "neo_default", crate::i18n::UiLang::En, req, true)
    }
    fn get_commands(&self) -> Value {
        crate::slash_commands::catalog_json(crate::i18n::UiLang::En)
    }
    fn on_slash_command(&self, req: SlashCommandReq) -> Result<Value, String> {
        execute_slash_command_on_backend(self, req, crate::i18n::UiLang::En)
    }
    fn get_wellness(&self) -> Value {
        let dir = crate::config_store::default_user_data_dir();
        let sum = crate::wellness_guard::get_wellness_summary(
            &dir,
            false,
            crate::wellness_guard::DEFAULT_WELLNESS_INTERVAL_MIN,
        );
        crate::wellness_guard::wellness_summary_json(&sum)
    }
    fn on_wellness_action(&self, req: WellnessActionReq) -> Result<Value, String> {
        let dir = crate::config_store::default_user_data_dir();
        execute_wellness_action_with_dir(
            &dir,
            "neo_default",
            false,
            crate::wellness_guard::DEFAULT_WELLNESS_INTERVAL_MIN,
            crate::i18n::UiLang::En,
            req,
            true,
        )
        .map(|(val, _, _)| val)
    }
    fn get_agent(&self) -> Value {
        let snap = crate::agent_secretary::current_agent_snapshot();
        crate::agent_secretary::agent_snapshot_json(&snap)
    }
    fn on_agent_action(&self, req: AgentActionReq) -> Result<Value, String> {
        let dir = crate::config_store::default_user_data_dir();
        execute_agent_action_with_dir(&dir, &[], crate::i18n::UiLang::En, req)
            .map(|(val, _)| val)
    }
    fn get_routines(&self) -> Value {
        let dir = crate::config_store::default_user_data_dir();
        let store = crate::agent_routines::load_routine_store(&dir);
        crate::agent_routines::routine_store_json(&store, crate::i18n::UiLang::En)
    }
    fn on_routine_action(&self, req: RoutineActionReq) -> Result<Value, String> {
        let dir = crate::config_store::default_user_data_dir();
        execute_routine_action_with_dir(&dir, &[], crate::i18n::UiLang::En, req, true)
            .map(|(val, _, _)| val)
    }
    fn get_organizer(&self) -> Value {
        let dir = crate::config_store::default_user_data_dir();
        crate::folder_organizer::organizer_status_json(&dir)
    }
    fn on_organizer_action(&self, req: OrganizeActionReq) -> Result<Value, String> {
        let dir = crate::config_store::default_user_data_dir();
        execute_organizer_action_with_dir(&dir, crate::i18n::UiLang::En, req).map(|(val, _)| val)
    }
    fn get_mcp_hub(&self) -> Value {
        let dir = crate::config_store::default_user_data_dir();
        crate::mcp_client::mcp_hub_status_json(&dir)
    }
    fn on_mcp_hub_action(&self, req: McpHubActionReq) -> Result<Value, String> {
        let dir = crate::config_store::default_user_data_dir();
        execute_mcp_hub_action_with_dir(&dir, crate::i18n::UiLang::En, req).map(|(val, _)| val)
    }
    fn get_model_advisor(&self) -> Value {
        let hw = crate::hw_advisor::detect_hardware_profile();
        let cur_model = self
            .get_settings()
            .get("model")
            .and_then(|v| v.as_str())
            .unwrap_or("auto")
            .to_string();
        let rep = crate::hw_advisor::evaluate_models(&hw, &cur_model, &[], crate::i18n::UiLang::En);
        serde_json::to_value(&rep).unwrap_or_else(|_| json!({}))
    }
    fn on_model_advisor_action(&self, req: ModelAdvisorActionReq) -> Result<Value, String> {
        let cur_model = self
            .get_settings()
            .get("model")
            .and_then(|v| v.as_str())
            .unwrap_or("auto")
            .to_string();
        execute_model_advisor_action_offline(&cur_model, crate::i18n::UiLang::En, req)
            .map(|(val, _, _)| val)
    }
    fn get_agent_security(&self) -> Value {
        crate::agent_secretary::security_status_json(20, None, crate::i18n::UiLang::En)
    }
    fn get_agent_approval(&self) -> Value {
        let snap = crate::agent_secretary::current_agent_snapshot();
        crate::agent_secretary::pending_approval_json(&snap, crate::i18n::UiLang::En)
    }
    fn on_agent_security_action(&self, req: AgentSecurityActionReq) -> Result<Value, String> {
        execute_agent_security_action_offline(crate::i18n::UiLang::En, req)
            .map(|(val, _, _)| val)
    }
    fn get_prompts(&self) -> Value {
        let dir = crate::config_store::default_user_data_dir();
        crate::prompt_templates::catalog_status_json(&dir, crate::i18n::UiLang::En)
    }
    fn on_prompt_action(&self, req: PromptActionReq) -> Result<Value, String> {
        let dir = crate::config_store::default_user_data_dir();
        execute_prompt_action_with_dir(&dir, crate::i18n::UiLang::En, req, true)
            .map(|(val, _)| val)
    }
    fn mcp_prompts_list(&self) -> Vec<Value> {
        let dir = crate::config_store::default_user_data_dir();
        crate::prompt_templates::mcp_prompts_list_json(&dir, crate::i18n::UiLang::En)
    }
    fn mcp_prompts_get(
        &self,
        name: &str,
        arguments: &std::collections::BTreeMap<String, String>,
    ) -> Result<Value, String> {
        let dir = crate::config_store::default_user_data_dir();
        crate::prompt_templates::mcp_prompts_get_json(
            &dir,
            name,
            arguments,
            crate::i18n::UiLang::En,
            true,
        )
    }
    fn get_memory(&self) -> Value {
        let store = crate::config_store::ConfigStore::new(Some(
            crate::config_store::default_user_data_dir(),
        ));
        crate::memory_vault::vault_status_json(&store, None, None, crate::i18n::UiLang::En)
    }
    fn on_memory_action(&self, req: MemoryActionReq) -> Result<Value, String> {
        let store = crate::config_store::ConfigStore::new(Some(
            crate::config_store::default_user_data_dir(),
        ));
        execute_memory_action_with_store(&store, crate::i18n::UiLang::En, req)
            .map(|(val, _)| val)
    }
    fn get_workspace(&self) -> Value {
        let dir = crate::config_store::default_user_data_dir();
        let store = crate::config_store::ConfigStore::new(Some(dir.clone()));
        let folders = store.get().knowledge_folders;
        crate::workspace_anchor::workspace_status_json(&dir, &folders, crate::i18n::UiLang::En, false)
    }
    fn on_workspace_action(&self, req: WorkspaceActionReq) -> Result<Value, String> {
        let dir = crate::config_store::default_user_data_dir();
        let store = crate::config_store::ConfigStore::new(Some(dir.clone()));
        let folders = store.get().knowledge_folders;
        execute_workspace_action_with_dir(&dir, &folders, crate::i18n::UiLang::En, req, true)
            .map(|(val, _)| val)
    }
    fn get_inbox(&self, filter: Option<&str>) -> Value {
        let dir = crate::config_store::default_user_data_dir();
        let store = crate::agent_inbox::load_inbox_store(&dir);
        let flt = filter
            .map(crate::agent_inbox::InboxFilter::from_str_lossy)
            .unwrap_or_default();
        crate::agent_inbox::inbox_status_json(&store, flt, crate::i18n::UiLang::En)
    }
    fn on_inbox_action(&self, req: InboxActionReq) -> Result<Value, String> {
        let dir = crate::config_store::default_user_data_dir();
        execute_inbox_action_with_dir(&dir, crate::i18n::UiLang::En, req, true)
            .map(|(val, _)| val)
    }
    fn get_agent_plan(&self) -> Value {
        crate::agent_secretary::current_preflight_plan_json(crate::i18n::UiLang::En)
    }
    fn on_agent_plan_action(&self, req: AgentPlanActionReq) -> Result<Value, String> {
        let dir = crate::config_store::default_user_data_dir();
        let store = crate::config_store::ConfigStore::new(Some(dir.clone()));
        let folders = store.get().knowledge_folders;
        execute_agent_plan_action_with_dir(&dir, &folders, crate::i18n::UiLang::En, req)
            .map(|(val, _)| val)
    }
    fn get_sentinel_budget(&self) -> Value {
        let snap = crate::agent_budget::current_global_budget_snapshot();
        crate::agent_budget::budget_snapshot_json(&snap, crate::i18n::UiLang::En)
    }
    fn on_sentinel_budget_action(&self, req: SentinelBudgetActionReq) -> Result<Value, String> {
        execute_sentinel_budget_action(crate::i18n::UiLang::En, req).map(|(val, _)| val)
    }
}

pub fn execute_sentinel_budget_action(
    default_lang: crate::i18n::UiLang,
    req: SentinelBudgetActionReq,
) -> Result<(Value, Option<String>), String> {
    let lang = req
        .lang
        .as_deref()
        .map(|s| match s.trim().to_ascii_lowercase().as_str() {
            "ko" | "kr" | "korean" => crate::i18n::UiLang::Ko,
            "ja" | "jp" | "japanese" => crate::i18n::UiLang::Ja,
            _ => crate::i18n::UiLang::En,
        })
        .unwrap_or(default_lang);

    let act = req.action.trim().to_ascii_lowercase();
    let eff = if act.is_empty() { "status" } else { act.as_str() };

    match eff {
        "status" | "hub" | "presets" => {
            let snap = crate::agent_budget::current_global_budget_snapshot();
            let mut val = crate::agent_budget::budget_snapshot_json(&snap, lang);
            let script = if req.speak || eff == "hub" {
                Some(crate::agent_budget::build_budget_hub_script(&snap, lang))
            } else {
                None
            };
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!(eff));
                if let Some(ref sc) = script {
                    map.insert("hub_script".to_string(), json!(sc));
                }
            }
            Ok((val, script))
        }
        "preset" => {
            let preset_raw = req
                .preset
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    "Missing 'preset'. Use: quick_safe, work_session, deep_focus.".to_string()
                })?;
            let preset = crate::agent_budget::BudgetPreset::parse(preset_raw).ok_or_else(|| {
                format!(
                    "Unsupported preset '{preset_raw}'. Use: quick_safe, work_session, deep_focus."
                )
            })?;
            let _ = crate::agent_secretary::grant_budget_preset_and_notify(preset, lang);
            let snap = crate::agent_budget::current_global_budget_snapshot();
            let mut val = crate::agent_budget::budget_snapshot_json(&snap, lang);
            let script = if req.speak {
                Some(crate::agent_budget::build_budget_hub_script(&snap, lang))
            } else {
                None
            };
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("preset"));
                map.insert("preset".to_string(), json!(preset.id()));
            }
            Ok((val, script))
        }
        "grant" => {
            if let Some(preset_raw) = req
                .preset
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let preset =
                    crate::agent_budget::BudgetPreset::parse(preset_raw).ok_or_else(|| {
                        format!(
                            "Unsupported preset '{preset_raw}'. Use: quick_safe, work_session, deep_focus."
                        )
                    })?;
                let _ = crate::agent_secretary::grant_budget_preset_and_notify(preset, lang);
            } else {
                let risk_raw = req.max_risk.as_deref().unwrap_or("low");
                let max_risk = crate::agent_budget::BudgetMaxRisk::parse(risk_raw)?;
                let mins = req.duration_mins.unwrap_or(15);
                let ops = req.max_ops.unwrap_or(5);
                let _ = crate::agent_secretary::grant_budget_custom_and_notify(
                    max_risk,
                    mins,
                    ops,
                    req.label.as_deref(),
                )?;
            }
            let snap = crate::agent_budget::current_global_budget_snapshot();
            let mut val = crate::agent_budget::budget_snapshot_json(&snap, lang);
            let script = if req.speak {
                Some(crate::agent_budget::build_budget_hub_script(&snap, lang))
            } else {
                None
            };
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("grant"));
            }
            Ok((val, script))
        }
        "revoke" | "off" | "stop" | "clear" => {
            let reason = req
                .reason
                .as_deref()
                .unwrap_or("Immediate user revoke (Fail-Closed)");
            let _ = crate::agent_secretary::revoke_budget_and_notify(reason);
            let snap = crate::agent_budget::current_global_budget_snapshot();
            let mut val = crate::agent_budget::budget_snapshot_json(&snap, lang);
            let script = if req.speak {
                Some(crate::agent_budget::build_budget_hub_script(&snap, lang))
            } else {
                None
            };
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("revoke"));
            }
            Ok((val, script))
        }
        "check" => {
            let action_key = req
                .action_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("diary_sync");
            let perm = crate::agent_plan::parse_step_permission(req.permission.as_deref())?;
            let risk = match req
                .risk_level
                .as_deref()
                .map(str::trim)
                .map(str::to_ascii_lowercase)
                .as_deref()
            {
                None | Some("") => crate::agent_plan::risk_for_permission(perm),
                Some("low") => crate::agent_secretary::ApprovalRiskLevel::Low,
                Some("medium") | Some("med") => crate::agent_secretary::ApprovalRiskLevel::Medium,
                Some("high") => crate::agent_secretary::ApprovalRiskLevel::High,
                Some(other) => {
                    return Err(format!(
                        "Unsupported risk_level '{other}'. Use: low, medium, high."
                    ));
                }
            };
            let scope = req.target_scope.as_deref().unwrap_or("local");
            let summary = req.reason.as_deref().unwrap_or("Dry-run budget evaluation");
            let dec = crate::agent_budget::check_global_budget(
                action_key, perm, risk, scope, summary,
            );
            let (decision_str, covered, circuit_breaker, detail) = match dec {
                crate::agent_budget::BudgetEvalDecision::AutoApproved {
                    remaining_ops,
                    max_ops,
                    ..
                } => (
                    "auto_approved",
                    true,
                    false,
                    format!("Covered by active lease ({remaining_ops}/{max_ops} remaining)"),
                ),
                crate::agent_budget::BudgetEvalDecision::CircuitBreakerBlocked { reason } => {
                    ("circuit_breaker_blocked", false, true, reason)
                }
                crate::agent_budget::BudgetEvalDecision::NotCoveredByScope { reason } => {
                    ("not_covered_by_scope", false, false, reason)
                }
                crate::agent_budget::BudgetEvalDecision::Inactive { reason } => {
                    ("inactive", false, false, reason)
                }
            };
            let snap = crate::agent_budget::current_global_budget_snapshot();
            let mut val = crate::agent_budget::budget_snapshot_json(&snap, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("check"));
                map.insert(
                    "evaluation".to_string(),
                    json!({
                        "action_key": action_key,
                        "decision": decision_str,
                        "would_auto_approve": covered,
                        "circuit_breaker_triggered": circuit_breaker,
                        "detail": detail,
                    }),
                );
            }
            Ok((val, None))
        }
        "open_chalkboard" | "open_board" | "board" => {
            let _ = crate::agent_secretary::set_budget_view(true);
            let snap = crate::agent_budget::current_global_budget_snapshot();
            let mut val = crate::agent_budget::budget_snapshot_json(&snap, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("open_chalkboard"));
                map.insert("budget_view".to_string(), json!(true));
            }
            Ok((val, None))
        }
        other => Err(format!(
            "Unsupported sentinel budget action '{other}'. Use: status, hub, preset, grant, revoke, check, open_chalkboard."
        )),
    }
}

pub fn execute_agent_plan_action_with_dir(
    config_dir: &std::path::Path,
    knowledge_folders: &[String],
    default_lang: crate::i18n::UiLang,
    req: AgentPlanActionReq,
) -> Result<(Value, Option<String>), String> {
    let lang = req
        .lang
        .as_deref()
        .map(|s| match s.trim().to_ascii_lowercase().as_str() {
            "ko" | "kr" | "korean" => crate::i18n::UiLang::Ko,
            "ja" | "jp" | "japanese" => crate::i18n::UiLang::Ja,
            _ => crate::i18n::UiLang::En,
        })
        .unwrap_or(default_lang);

    let act = req.action.trim().to_ascii_lowercase();
    let eff = if act.is_empty() { "status" } else { act.as_str() };

    match eff {
        "status" | "list" | "hub" | "presets" => {
            let mut val = crate::agent_secretary::current_preflight_plan_json(lang);
            let snap = crate::agent_secretary::current_agent_snapshot();
            let script = if req.speak || eff == "hub" {
                Some(crate::agent_plan::build_plan_hub_script(
                    snap.preflight_plan.as_ref(),
                    lang,
                ))
            } else {
                None
            };
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!(eff));
                if let Some(ref sc) = script {
                    map.insert("hub_script".to_string(), json!(sc));
                }
            }
            Ok((val, script))
        }
        "stage" | "stage_preset" => {
            let snap = if let Some(preset_raw) = req
                .preset
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let preset = crate::agent_secretary::SecretaryPreset::parse(preset_raw)
                    .ok_or_else(|| {
                        format!(
                            "Unsupported preset '{preset_raw}'. Use: morning_prep, clipboard_triage, knowledge_audit, daily_wrapup."
                        )
                    })?;
                crate::agent_secretary::stage_preset_preflight_plan(preset, lang)
            } else if let Some(title) = req.title.as_deref().map(str::trim).filter(|s| !s.is_empty())
            {
                let steps = req.steps.unwrap_or_default();
                crate::agent_secretary::stage_custom_preflight_plan(title, &steps, lang)?
            } else {
                return Err(
                    "Provide either 'preset' or ('title' + 'steps') for action 'stage'."
                        .to_string(),
                );
            };
            let mut val = crate::agent_secretary::current_preflight_plan_json(lang);
            let script = if req.speak {
                Some(crate::agent_plan::build_plan_hub_script(
                    snap.preflight_plan.as_ref(),
                    lang,
                ))
            } else {
                None
            };
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("stage"));
                if let Some(ref sc) = script {
                    map.insert("hub_script".to_string(), json!(sc));
                }
            }
            Ok((val, script))
        }
        "toggle_step" | "toggle" => {
            let step_id = req
                .step_id
                .ok_or_else(|| "Missing 'step_id' for toggle_step.".to_string())?;
            let (snap, now_enabled) = crate::agent_secretary::toggle_preflight_step(step_id)?;
            let mut val = crate::agent_secretary::current_preflight_plan_json(lang);
            let script = if req.speak {
                Some(crate::agent_plan::build_plan_hub_script(
                    snap.preflight_plan.as_ref(),
                    lang,
                ))
            } else {
                None
            };
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("toggle_step"));
                map.insert("step_id".to_string(), json!(step_id));
                map.insert("enabled".to_string(), json!(now_enabled));
            }
            Ok((val, script))
        }
        "set_step" => {
            let step_id = req
                .step_id
                .ok_or_else(|| "Missing 'step_id' for set_step.".to_string())?;
            let enabled = req
                .enabled
                .ok_or_else(|| "Missing 'enabled' boolean for set_step.".to_string())?;
            let snap = crate::agent_secretary::set_preflight_step_enabled(step_id, enabled)?;
            let mut val = crate::agent_secretary::current_preflight_plan_json(lang);
            let script = if req.speak {
                Some(crate::agent_plan::build_plan_hub_script(
                    snap.preflight_plan.as_ref(),
                    lang,
                ))
            } else {
                None
            };
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("set_step"));
                map.insert("step_id".to_string(), json!(step_id));
                map.insert("enabled".to_string(), json!(enabled));
            }
            Ok((val, script))
        }
        "set_steps" => {
            let ids = req
                .enabled_step_ids
                .ok_or_else(|| "Missing 'enabled_step_ids' array for set_steps.".to_string())?;
            let snap = crate::agent_secretary::set_preflight_steps_enabled(&ids)?;
            let mut val = crate::agent_secretary::current_preflight_plan_json(lang);
            let script = if req.speak {
                Some(crate::agent_plan::build_plan_hub_script(
                    snap.preflight_plan.as_ref(),
                    lang,
                ))
            } else {
                None
            };
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("set_steps"));
            }
            Ok((val, script))
        }
        "select_all" | "reset" => {
            let snap = crate::agent_secretary::select_all_preflight_steps()?;
            let mut val = crate::agent_secretary::current_preflight_plan_json(lang);
            let script = if req.speak {
                Some(crate::agent_plan::build_plan_hub_script(
                    snap.preflight_plan.as_ref(),
                    lang,
                ))
            } else {
                None
            };
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("select_all"));
            }
            Ok((val, script))
        }
        "add_step" | "add" => {
            let step_title = req
                .step_title
                .as_deref()
                .or(req.title.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Missing non-empty 'step_title' for add_step.".to_string())?;
            let perm = crate::agent_plan::parse_step_permission(req.permission.as_deref())?;
            let (snap, added) =
                crate::agent_secretary::add_preflight_custom_step(step_title, perm, lang)?;
            let mut val = crate::agent_secretary::current_preflight_plan_json(lang);
            let script = if req.speak {
                Some(crate::agent_plan::build_plan_hub_script(
                    snap.preflight_plan.as_ref(),
                    lang,
                ))
            } else {
                None
            };
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("add_step"));
                map.insert("added_step".to_string(), json!(added));
            }
            Ok((val, script))
        }
        "remove_step" | "remove" => {
            let step_id = req
                .step_id
                .ok_or_else(|| "Missing 'step_id' for remove_step.".to_string())?;
            let snap = crate::agent_secretary::remove_preflight_custom_step(step_id)?;
            let mut val = crate::agent_secretary::current_preflight_plan_json(lang);
            let script = if req.speak {
                Some(crate::agent_plan::build_plan_hub_script(
                    snap.preflight_plan.as_ref(),
                    lang,
                ))
            } else {
                None
            };
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("remove_step"));
                map.insert("removed_step_id".to_string(), json!(step_id));
            }
            Ok((val, script))
        }
        "run" | "execute" => {
            let snap = crate::agent_secretary::execute_staged_preflight_plan(
                config_dir,
                req.clipboard_text.as_deref(),
                knowledge_folders,
                lang,
            )?;
            let skipped_steps = snap
                .mission
                .steps
                .iter()
                .filter(|s| s.status == crate::agent_secretary::StepStatus::Skipped)
                .count();
            let mut val = crate::agent_secretary::current_preflight_plan_json(lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("run"));
                map.insert("skipped_steps_executed".to_string(), json!(skipped_steps));
                map.insert("mission".to_string(), json!(snap.mission));
            }
            let script = if req.speak {
                Some(crate::agent_secretary::build_mission_report_script(&snap, lang))
            } else {
                None
            };
            Ok((val, script))
        }
        "cancel" | "clear" => {
            let _ = crate::agent_secretary::cancel_preflight_plan();
            let mut val = crate::agent_secretary::current_preflight_plan_json(lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("cancel"));
            }
            Ok((val, None))
        }
        "open_chalkboard" | "board" => {
            let _ = crate::agent_secretary::set_plan_view(true, lang);
            let mut val = crate::agent_secretary::current_preflight_plan_json(lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("open_chalkboard"));
                map.insert("plan_view".to_string(), json!(true));
            }
            Ok((val, None))
        }
        other => Err(format!(
            "Unsupported agent plan action '{other}'. Use: status, hub, presets, stage, toggle_step, set_step, set_steps, select_all, add_step, remove_step, run, cancel, open_chalkboard."
        )),
    }
}

pub fn execute_inbox_action_with_dir(
    config_dir: &std::path::Path,
    default_lang: crate::i18n::UiLang,
    req: InboxActionReq,
    persist: bool,
) -> Result<(Value, Option<String>), String> {
    let lang = req
        .lang
        .as_deref()
        .map(|s| match s.trim().to_ascii_lowercase().as_str() {
            "ko" | "kr" | "korean" => crate::i18n::UiLang::Ko,
            "ja" | "jp" | "japanese" => crate::i18n::UiLang::Ja,
            _ => crate::i18n::UiLang::En,
        })
        .unwrap_or(default_lang);

    let act = req.action.trim().to_ascii_lowercase();
    let eff = if act.is_empty() { "list" } else { act.as_str() };
    let filter = req
        .filter
        .as_deref()
        .map(crate::agent_inbox::InboxFilter::from_str_lossy)
        .unwrap_or_default();

    match eff {
        "list" | "status" | "hub" => {
            let store = crate::agent_inbox::load_inbox_store(config_dir);
            let mut val = crate::agent_inbox::inbox_status_json(&store, filter, lang);
            let script = if req.speak || eff == "hub" {
                Some(crate::agent_inbox::build_inbox_hub_script(&store, filter, lang))
            } else {
                None
            };
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!(eff));
                if let Some(ref sc) = script {
                    map.insert("hub_script".to_string(), json!(sc));
                }
            }
            Ok((val, script))
        }
        "digest" | "export_markdown" => {
            let store = crate::agent_inbox::load_inbox_store(config_dir);
            let digest = crate::agent_inbox::build_inbox_digest(&store, lang);
            let script = if req.speak {
                Some(crate::agent_inbox::build_inbox_digest_balloon_script(&store, lang))
            } else {
                None
            };
            let mut val = json!({
                "action": eff,
                "total_count": digest.total_count,
                "unread_count": digest.unread_count,
                "pending_count": digest.pending_count,
                "unread_pending_count": digest.unread_pending_count,
                "unread_completed_count": digest.unread_completed_count,
                "unread_error_count": digest.unread_error_count,
                "pinned_count": digest.pinned_count,
                "headline": digest.headline,
                "highlights": digest.highlights,
                "markdown": digest.markdown,
            });
            if let Some(ref sc) = script {
                if let Some(map) = val.as_object_mut() {
                    map.insert("hub_script".to_string(), json!(sc));
                }
            }
            Ok((val, script))
        }
        "push" | "add" => {
            let title = req.title.as_deref().unwrap_or("");
            let summary = req.summary.as_deref().unwrap_or("");
            let source = req
                .source
                .as_deref()
                .map(crate::agent_inbox::InboxSource::from_str_lossy)
                .unwrap_or(crate::agent_inbox::InboxSource::System);
            let severity = req
                .severity
                .as_deref()
                .map(crate::agent_inbox::InboxSeverity::from_str_lossy)
                .unwrap_or(crate::agent_inbox::InboxSeverity::Info);
            let hint = req.action_hint.as_deref().unwrap_or("");
            let entry = crate::agent_inbox::push_inbox_item(
                config_dir, source, severity, title, summary, hint, persist,
            )?;
            let store = crate::agent_inbox::load_inbox_store(config_dir);
            let mut val = crate::agent_inbox::inbox_status_json(&store, filter, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("push"));
                map.insert("entry".to_string(), json!(entry));
            }
            let script = if req.speak {
                Some(crate::agent_inbox::build_inbox_hub_script(&store, filter, lang))
            } else {
                None
            };
            Ok((val, script))
        }
        "mark_read" | "read" => {
            let id = req.id.ok_or_else(|| "Missing 'id' for mark_read.".to_string())?;
            let read_val = req.read.unwrap_or(true);
            let entry = crate::agent_inbox::mark_inbox_read(config_dir, id, read_val, persist)?;
            let store = crate::agent_inbox::load_inbox_store(config_dir);
            let mut val = crate::agent_inbox::inbox_status_json(&store, filter, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("mark_read"));
                map.insert("entry".to_string(), json!(entry));
            }
            Ok((val, None))
        }
        "mark_all_read" | "read_all" => {
            let updated = crate::agent_inbox::mark_all_inbox_read(config_dir, persist)?;
            let store = crate::agent_inbox::load_inbox_store(config_dir);
            let mut val = crate::agent_inbox::inbox_status_json(&store, filter, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("mark_all_read"));
                map.insert("updated_count".to_string(), json!(updated));
            }
            let script = if req.speak {
                Some(crate::agent_inbox::build_inbox_hub_script(&store, filter, lang))
            } else {
                None
            };
            Ok((val, script))
        }
        "toggle_pin" | "pin" => {
            let id = req.id.ok_or_else(|| "Missing 'id' for toggle_pin.".to_string())?;
            let entry = crate::agent_inbox::toggle_inbox_pin(config_dir, id, persist)?;
            let store = crate::agent_inbox::load_inbox_store(config_dir);
            let mut val = crate::agent_inbox::inbox_status_json(&store, filter, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("toggle_pin"));
                map.insert("entry".to_string(), json!(entry));
            }
            Ok((val, None))
        }
        "dismiss" | "delete" | "remove" => {
            let id = req.id.ok_or_else(|| "Missing 'id' for dismiss.".to_string())?;
            let removed = crate::agent_inbox::dismiss_inbox_item(config_dir, id, persist)?;
            let store = crate::agent_inbox::load_inbox_store(config_dir);
            let mut val = crate::agent_inbox::inbox_status_json(&store, filter, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("dismiss"));
                map.insert("removed".to_string(), json!(removed));
            }
            Ok((val, None))
        }
        "clear_read" | "clear" => {
            let removed = crate::agent_inbox::clear_inbox_items(config_dir, false, persist)?;
            let store = crate::agent_inbox::load_inbox_store(config_dir);
            let mut val = crate::agent_inbox::inbox_status_json(&store, filter, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("clear_read"));
                map.insert("removed_count".to_string(), json!(removed));
            }
            Ok((val, None))
        }
        "clear_all" => {
            let removed = crate::agent_inbox::clear_inbox_items(config_dir, true, persist)?;
            let store = crate::agent_inbox::load_inbox_store(config_dir);
            let mut val = crate::agent_inbox::inbox_status_json(&store, filter, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("clear_all"));
                map.insert("removed_count".to_string(), json!(removed));
            }
            Ok((val, None))
        }
        "open_chalkboard" | "board" => {
            let _ = crate::agent_secretary::set_inbox_view(true);
            let store = crate::agent_inbox::load_inbox_store(config_dir);
            let mut val = crate::agent_inbox::inbox_status_json(&store, filter, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("open_chalkboard"));
                map.insert("inbox_view".to_string(), json!(true));
            }
            Ok((val, None))
        }
        other => Err(format!(
            "Unsupported inbox action '{other}'. Use: list, hub, digest, push, mark_read, mark_all_read, toggle_pin, dismiss, clear_read, clear_all, open_chalkboard."
        )),
    }
}

pub fn execute_workspace_action_with_dir(
    config_dir: &std::path::Path,
    knowledge_folders: &[String],
    default_lang: crate::i18n::UiLang,
    req: WorkspaceActionReq,
    persist: bool,
) -> Result<(Value, Option<String>), String> {
    let lang = req
        .lang
        .as_deref()
        .map(|s| match s.trim().to_ascii_lowercase().as_str() {
            "ko" | "kr" | "korean" => crate::i18n::UiLang::Ko,
            "ja" | "jp" | "japanese" => crate::i18n::UiLang::Ja,
            _ => crate::i18n::UiLang::En,
        })
        .unwrap_or(default_lang);

    let act = req.action.trim().to_ascii_lowercase();
    let eff = if act.is_empty() { "list" } else { act.as_str() };
    let page = req.page.unwrap_or(0).min(1);

    match eff {
        "list" | "status" | "hub" | "active" => {
            let mut val = crate::workspace_anchor::workspace_status_json(
                config_dir,
                knowledge_folders,
                lang,
                false,
            );
            let script = if req.speak || eff == "hub" {
                Some(crate::workspace_anchor::build_workspace_hub_script(
                    config_dir,
                    knowledge_folders,
                    page,
                    lang,
                ))
            } else {
                None
            };
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!(eff));
                map.insert("page".to_string(), json!(page));
                if let Some(ref sc) = script {
                    map.insert("hub_script".to_string(), json!(sc));
                }
            }
            Ok((val, script))
        }
        "pin" | "add" | "upsert" => {
            let path = req.path.as_deref().unwrap_or("");
            let tags = req.tags.unwrap_or_default();
            let set_active = req.set_active.unwrap_or(true);
            let pinned = crate::workspace_anchor::pin_workspace(
                config_dir,
                path,
                req.name.as_deref(),
                req.note.as_deref(),
                &tags,
                set_active,
                persist,
            )?;
            let mut val = crate::workspace_anchor::workspace_status_json(
                config_dir,
                knowledge_folders,
                lang,
                false,
            );
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("pin"));
                map.insert("pinned_id".to_string(), json!(pinned.id));
                map.insert("pinned_name".to_string(), json!(pinned.name));
                map.insert("pinned_display_path".to_string(), json!(pinned.display_path));
            }
            let script = if req.speak {
                Some(crate::workspace_anchor::build_workspace_hub_script(
                    config_dir,
                    knowledge_folders,
                    0,
                    lang,
                ))
            } else {
                None
            };
            Ok((val, script))
        }
        "select" | "use" | "activate" => {
            let target = req
                .id
                .as_deref()
                .or(req.name.as_deref())
                .unwrap_or("");
            let chosen = crate::workspace_anchor::select_workspace(config_dir, target, persist)?;
            let mut val = crate::workspace_anchor::workspace_status_json(
                config_dir,
                knowledge_folders,
                lang,
                false,
            );
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("select"));
                map.insert("selected_id".to_string(), json!(chosen.id));
                map.insert("selected_name".to_string(), json!(chosen.name));
            }
            let script = if req.speak {
                Some(crate::workspace_anchor::build_workspace_hub_script(
                    config_dir,
                    knowledge_folders,
                    0,
                    lang,
                ))
            } else {
                None
            };
            Ok((val, script))
        }
        "note" | "annotate" => {
            let target = req.id.as_deref().or(req.name.as_deref());
            let note = req.note.as_deref().unwrap_or("");
            let updated =
                crate::workspace_anchor::update_workspace_note(config_dir, target, note, persist)?;
            let mut val = crate::workspace_anchor::workspace_status_json(
                config_dir,
                knowledge_folders,
                lang,
                false,
            );
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("note"));
                map.insert("updated_id".to_string(), json!(updated.id));
                map.insert("updated_note".to_string(), json!(updated.note));
            }
            let script = if req.speak {
                Some(crate::workspace_anchor::build_workspace_hub_script(
                    config_dir,
                    knowledge_folders,
                    0,
                    lang,
                ))
            } else {
                None
            };
            Ok((val, script))
        }
        "unpin" | "delete" | "del" | "remove" => {
            let target = req
                .id
                .as_deref()
                .or(req.name.as_deref())
                .unwrap_or("");
            let removed = crate::workspace_anchor::unpin_workspace(config_dir, target, persist)?;
            let mut val = crate::workspace_anchor::workspace_status_json(
                config_dir,
                knowledge_folders,
                lang,
                false,
            );
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("unpin"));
                map.insert("removed".to_string(), json!(removed));
                map.insert("target".to_string(), json!(target.trim()));
            }
            let script = if req.speak {
                Some(crate::workspace_anchor::build_workspace_hub_script(
                    config_dir,
                    knowledge_folders,
                    0,
                    lang,
                ))
            } else {
                None
            };
            Ok((val, script))
        }
        "scan" | "rescan" | "refresh" => {
            let target = req.id.as_deref().or(req.name.as_deref());
            let _ = crate::workspace_anchor::rescan_workspaces(config_dir, target, persist)?;
            let mut val = crate::workspace_anchor::workspace_status_json(
                config_dir,
                knowledge_folders,
                lang,
                false,
            );
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("scan"));
            }
            let script = if req.speak {
                Some(crate::workspace_anchor::build_workspace_hub_script(
                    config_dir,
                    knowledge_folders,
                    0,
                    lang,
                ))
            } else {
                None
            };
            Ok((val, script))
        }
        "clear" => {
            let removed_count = crate::workspace_anchor::clear_workspaces(config_dir, persist)?;
            let mut val = crate::workspace_anchor::workspace_status_json(
                config_dir,
                knowledge_folders,
                lang,
                false,
            );
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("clear"));
                map.insert("removed_count".to_string(), json!(removed_count));
            }
            Ok((val, None))
        }
        "export_markdown" | "export" => {
            let snap = crate::workspace_anchor::snapshot_workspaces(config_dir, knowledge_folders);
            let markdown = crate::workspace_anchor::export_workspace_markdown(&snap, lang);
            let mut val = crate::workspace_anchor::workspace_status_json(
                config_dir,
                knowledge_folders,
                lang,
                false,
            );
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("export_markdown"));
                map.insert("markdown".to_string(), json!(markdown));
            }
            Ok((val, None))
        }
        other => Err(format!(
            "Unsupported workspace action: '{other}'. Expected list, hub, active, pin, select, note, unpin, scan, clear, or export_markdown."
        )),
    }
}

pub fn execute_memory_action_with_store(
    store: &crate::config_store::ConfigStore,
    default_lang: crate::i18n::UiLang,
    req: MemoryActionReq,
) -> Result<(Value, Option<String>), String> {
    let lang = req
        .lang
        .as_deref()
        .map(|s| match s.trim().to_ascii_lowercase().as_str() {
            "ko" | "kr" | "korean" => crate::i18n::UiLang::Ko,
            "ja" | "jp" | "japanese" => crate::i18n::UiLang::Ja,
            _ => crate::i18n::UiLang::En,
        })
        .unwrap_or(default_lang);

    let act = req.action.trim().to_ascii_lowercase();
    let eff = if act.is_empty() { "list" } else { act.as_str() };
    let page = req.page.unwrap_or(0).min(1);
    let shell_ref = req
        .shell_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    match eff {
        "list" | "status" | "hub" | "search" => {
            let query_ref = req
                .query
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let mut val =
                crate::memory_vault::vault_status_json(store, shell_ref, query_ref, lang);
            let script = if req.speak || eff == "hub" {
                Some(crate::memory_vault::build_memory_hub_script(
                    store, shell_ref, page, lang,
                ))
            } else {
                None
            };
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!(eff));
                map.insert("page".to_string(), json!(page));
                if let Some(ref sc) = script {
                    map.insert("hub_script".to_string(), json!(sc));
                }
            }
            Ok((val, script))
        }
        "add" | "upsert" | "save" => {
            let title = req.title.as_deref().unwrap_or("");
            let content = req.content.as_deref().unwrap_or("");
            let saved =
                crate::memory_vault::upsert_memory_safe(store, shell_ref, title, content)?;
            let mut val = crate::memory_vault::vault_status_json(store, shell_ref, None, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("upsert"));
                map.insert("saved_title".to_string(), json!(saved.title));
                map.insert("saved_updated_at".to_string(), json!(saved.updated_at));
            }
            let script = if req.speak {
                Some(crate::memory_vault::build_memory_hub_script(
                    store, shell_ref, 0, lang,
                ))
            } else {
                None
            };
            Ok((val, script))
        }
        "delete" | "del" | "remove" => {
            let title = req.title.as_deref().unwrap_or("");
            let deleted = crate::memory_vault::delete_memory_safe(store, shell_ref, title)?;
            let mut val = crate::memory_vault::vault_status_json(store, shell_ref, None, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("delete"));
                map.insert("deleted".to_string(), json!(deleted));
                map.insert("deleted_title".to_string(), json!(title.trim()));
            }
            let script = if req.speak {
                Some(crate::memory_vault::build_memory_hub_script(
                    store, shell_ref, 0, lang,
                ))
            } else {
                None
            };
            Ok((val, script))
        }
        "clear" => {
            let removed_count = crate::memory_vault::clear_memories_safe(store, shell_ref);
            let mut val = crate::memory_vault::vault_status_json(store, shell_ref, None, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("clear"));
                map.insert("removed_count".to_string(), json!(removed_count));
            }
            let script = if req.speak {
                Some(crate::memory_vault::build_memory_hub_script(
                    store, shell_ref, 0, lang,
                ))
            } else {
                None
            };
            Ok((val, script))
        }
        "add_interest" => {
            let topic = req.topic.as_deref().unwrap_or("");
            let interests = crate::memory_vault::add_interest_safe(store, shell_ref, topic)?;
            let mut val = crate::memory_vault::vault_status_json(store, shell_ref, None, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("add_interest"));
                map.insert("interests".to_string(), json!(interests));
            }
            let script = if req.speak {
                Some(crate::memory_vault::build_memory_hub_script(
                    store, shell_ref, 1, lang,
                ))
            } else {
                None
            };
            Ok((val, script))
        }
        "remove_interest" => {
            let topic = req.topic.as_deref().unwrap_or("");
            let interests = crate::memory_vault::remove_interest_safe(store, shell_ref, topic)?;
            let mut val = crate::memory_vault::vault_status_json(store, shell_ref, None, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("remove_interest"));
                map.insert("interests".to_string(), json!(interests));
            }
            let script = if req.speak {
                Some(crate::memory_vault::build_memory_hub_script(
                    store, shell_ref, 1, lang,
                ))
            } else {
                None
            };
            Ok((val, script))
        }
        "clear_interests" => {
            let removed_count = crate::memory_vault::clear_interests_safe(store, shell_ref);
            let mut val = crate::memory_vault::vault_status_json(store, shell_ref, None, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("clear_interests"));
                map.insert("removed_count".to_string(), json!(removed_count));
            }
            let script = if req.speak {
                Some(crate::memory_vault::build_memory_hub_script(
                    store, shell_ref, 1, lang,
                ))
            } else {
                None
            };
            Ok((val, script))
        }
        "export_markdown" | "export" => {
            let snap = crate::memory_vault::snapshot_for_shell(store, shell_ref, None);
            let markdown = crate::memory_vault::export_vault_markdown(&snap, lang);
            let mut val = crate::memory_vault::vault_status_json(store, shell_ref, None, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("export_markdown"));
                map.insert("markdown".to_string(), json!(markdown));
            }
            Ok((val, None))
        }
        other => Err(format!(
            "Unsupported memory action: '{other}'. Expected list, hub, search, upsert, delete, clear, add_interest, remove_interest, clear_interests, or export_markdown."
        )),
    }
}

pub fn execute_prompt_action_with_dir(
    config_dir: &std::path::Path,
    default_lang: crate::i18n::UiLang,
    req: PromptActionReq,
    persist: bool,
) -> Result<(Value, Option<String>), String> {
    let lang = req
        .lang
        .as_deref()
        .map(|s| match s.trim().to_ascii_lowercase().as_str() {
            "ko" | "kr" | "korean" => crate::i18n::UiLang::Ko,
            "ja" | "jp" | "japanese" => crate::i18n::UiLang::Ja,
            _ => crate::i18n::UiLang::En,
        })
        .unwrap_or(default_lang);

    let act = req.action.trim().to_ascii_lowercase();
    let eff = if act.is_empty() { "list" } else { act.as_str() };
    let page = req.page.unwrap_or(0).min(1);

    match eff {
        "list" | "status" | "hub" => {
            let mut val = crate::prompt_templates::catalog_status_json(config_dir, lang);
            let script = if req.speak || eff == "hub" {
                Some(crate::prompt_templates::build_prompt_hub_script(
                    config_dir, page, lang,
                ))
            } else {
                None
            };
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!(eff));
                map.insert("page".to_string(), json!(page));
                if let Some(ref sc) = script {
                    map.insert("hub_script".to_string(), json!(sc));
                }
            }
            Ok((val, script))
        }
        "render" | "run" => {
            let id = req.id.as_deref().unwrap_or("");
            let rendered = crate::prompt_templates::render_prompt_by_id(
                config_dir,
                id,
                req.input.as_deref(),
                req.clipboard.as_deref(),
                lang,
                req.arguments.as_ref(),
                eff == "run",
                persist,
            )?;
            let script = if req.speak {
                let preview = crate::morning_briefing::escape_sakura_plain(
                    &rendered.redacted_preview,
                );
                let title = crate::morning_briefing::escape_sakura_plain(&rendered.title);
                Some(match lang {
                    crate::i18n::UiLang::Ko => format!(
                        "\\_q\\0\\s[5]✨ 템플릿 준비 완료: {title}\\n{preview}\\_q\\e"
                    ),
                    crate::i18n::UiLang::Ja => format!(
                        "\\_q\\0\\s[5]✨ テンプレート展開完了: {title}\\n{preview}\\_q\\e"
                    ),
                    crate::i18n::UiLang::En => format!(
                        "\\_q\\0\\s[5]✨ Prompt Ready: {title}\\n{preview}\\_q\\e"
                    ),
                })
            } else {
                None
            };
            let val = json!({
                "action": eff,
                "id": rendered.id,
                "title": rendered.title,
                "category": rendered.category,
                "builtin": rendered.builtin,
                "rendered_prompt": rendered.prompt_text,
                "redacted_preview": rendered.redacted_preview,
                "used_clipboard": rendered.used_clipboard,
                "missing_vars": rendered.missing_vars,
                "use_count": rendered.use_count,
                "copy_only": req.copy_only,
            });
            Ok((val, script))
        }
        "upsert" | "add" | "save" => {
            let id = req.id.as_deref().unwrap_or("");
            let title = req.title.as_deref().unwrap_or("");
            let body = req.body.as_deref().unwrap_or("");
            let saved = crate::prompt_templates::upsert_custom_template(
                config_dir,
                id,
                title,
                req.description.as_deref(),
                req.category.as_deref(),
                body,
                persist,
            )?;
            let mut val = crate::prompt_templates::catalog_status_json(config_dir, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("upsert"));
                map.insert("saved_id".to_string(), json!(saved.id));
                map.insert("saved_title".to_string(), json!(saved.title(lang)));
            }
            let script = if req.speak {
                Some(crate::prompt_templates::build_prompt_hub_script(
                    config_dir, 0, lang,
                ))
            } else {
                None
            };
            Ok((val, script))
        }
        "delete" | "remove" | "del" => {
            let id = req.id.as_deref().unwrap_or("");
            let removed = crate::prompt_templates::delete_custom_template(config_dir, id, persist)?;
            let mut val = crate::prompt_templates::catalog_status_json(config_dir, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("delete"));
                map.insert("deleted".to_string(), json!(removed));
                map.insert("deleted_id".to_string(), json!(id.trim().to_ascii_lowercase()));
            }
            let script = if req.speak {
                Some(crate::prompt_templates::build_prompt_hub_script(
                    config_dir, 0, lang,
                ))
            } else {
                None
            };
            Ok((val, script))
        }
        "reset_custom" => {
            let count = crate::prompt_templates::reset_custom_templates(config_dir, persist)?;
            let mut val = crate::prompt_templates::catalog_status_json(config_dir, lang);
            if let Some(map) = val.as_object_mut() {
                map.insert("action".to_string(), json!("reset_custom"));
                map.insert("removed_count".to_string(), json!(count));
            }
            let script = if req.speak {
                Some(crate::prompt_templates::build_prompt_hub_script(
                    config_dir, 0, lang,
                ))
            } else {
                None
            };
            Ok((val, script))
        }
        other => Err(format!(
            "Unsupported prompt action: '{other}'. Expected list, hub, render, run, upsert, delete, or reset_custom."
        )),
    }
}

pub fn execute_agent_security_action_offline(
    default_lang: crate::i18n::UiLang,
    req: AgentSecurityActionReq,
) -> Result<(Value, bool, Option<String>), String> {
    let lang = req
        .lang
        .as_deref()
        .map(|s| match s.trim().to_ascii_lowercase().as_str() {
            "ko" | "kr" | "korean" => crate::i18n::UiLang::Ko,
            "ja" | "jp" | "japanese" => crate::i18n::UiLang::Ja,
            _ => crate::i18n::UiLang::En,
        })
        .unwrap_or(default_lang);

    let lim = req.limit.unwrap_or(20).clamp(1, crate::agent_secretary::MAX_AUDIT_ENTRIES);
    let act = req.action.trim().to_ascii_lowercase();
    let eff = if act.is_empty() { "status" } else { act.as_str() };

    let mut open_security_board = false;
    let mut script: Option<String> = None;
    let mut extra_markdown: Option<String> = None;
    let mut removed_flag: Option<bool> = None;

    match eff {
        "status" | "list" | "audit" => {
            if req.speak {
                script = Some(crate::agent_secretary::build_security_policy_balloon_script(lang));
            }
        }
        "hub" => {
            script = Some(crate::agent_secretary::build_security_policy_balloon_script(lang));
        }
        "board" | "open_board" => {
            let _ = crate::agent_secretary::set_security_view(true);
            open_security_board = true;
            if req.speak {
                script = Some(crate::agent_secretary::build_security_policy_balloon_script(lang));
            }
        }
        "close_security" | "mission_view" => {
            let _ = crate::agent_secretary::set_security_view(false);
        }
        "toggle_board" => {
            let snap = crate::agent_secretary::toggle_security_view();
            open_security_board = snap.security_view;
        }
        "revoke" => {
            let key = req
                .action_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Missing 'action_key' for revoke action".to_string())?;
            let (_, removed) = crate::agent_secretary::revoke_policy_rule(key)?;
            removed_flag = Some(removed);
            if req.speak {
                script = Some(crate::agent_secretary::build_security_policy_balloon_script(lang));
            }
        }
        "clear_policies" | "clear" => {
            let _ = crate::agent_secretary::clear_always_allowed_policy(None);
            if req.speak {
                script = Some(crate::agent_secretary::build_security_policy_balloon_script(lang));
            }
        }
        "clear_audit" => {
            let _ = crate::agent_secretary::clear_audit_log();
            if req.speak {
                script = Some(crate::agent_secretary::build_security_policy_balloon_script(lang));
            }
        }
        "export_markdown" | "export" => {
            extra_markdown = Some(crate::agent_secretary::export_security_audit_markdown(lang));
        }
        other => {
            return Err(format!(
                "Invalid security action '{other}' (expected status|hub|board|toggle_board|close_security|revoke|clear_policies|clear_audit|export_markdown)"
            ));
        }
    }

    let mut val = crate::agent_secretary::security_status_json(
        lim,
        req.decision.as_deref(),
        lang,
    );
    if let Some(map) = val.as_object_mut() {
        map.insert("action".to_string(), json!(eff));
        if let Some(rm) = removed_flag {
            map.insert("removed".to_string(), json!(rm));
        }
        if let Some(ref md) = extra_markdown {
            map.insert("markdown".to_string(), json!(md));
        }
        if let Some(ref sc) = script {
            map.insert("balloon_script".to_string(), json!(sc));
        }
    }
    Ok((val, open_security_board, script))
}

pub fn execute_model_advisor_action_offline(
    current_model: &str,
    default_lang: crate::i18n::UiLang,
    req: ModelAdvisorActionReq,
) -> Result<(Value, Option<crate::config_store::ConfigPatch>, Option<String>), String> {
    let lang = req
        .lang
        .as_deref()
        .map(|s| match s.trim().to_ascii_lowercase().as_str() {
            "ko" | "kr" | "korean" => crate::i18n::UiLang::Ko,
            "ja" | "jp" | "japanese" => crate::i18n::UiLang::Ja,
            _ => crate::i18n::UiLang::En,
        })
        .unwrap_or(default_lang);

    let mut hw = crate::hw_advisor::detect_hardware_profile();
    if let Some(ram) = req.ram_gb {
        if !ram.is_finite() || !(1.0..=1024.0).contains(&ram) {
            return Err("Invalid ram_gb: must be finite and within 1.0..=1024.0".to_string());
        }
        hw = crate::hw_advisor::HardwareProfile::from_specs(
            ram,
            (ram * 0.65).max(1.0),
            req.cpu_cores.unwrap_or(hw.cpu_cores),
            &hw.os,
            &hw.arch,
            hw.unified_memory,
        );
    } else if let Some(cores) = req.cpu_cores {
        if cores == 0 || cores > 256 {
            return Err("Invalid cpu_cores: must be within 1..=256".to_string());
        }
        hw.cpu_cores = cores;
    }

    let act = req.action.trim().to_ascii_lowercase();
    let eff = if act.is_empty() { "status" } else { act.as_str() };

    match eff {
        "status" | "hub" => {
            let report = crate::hw_advisor::evaluate_models(&hw, current_model, &[], lang);
            let script = if eff == "hub" || req.speak {
                Some(crate::hw_advisor::build_hw_advisor_hub_script(&report, lang))
            } else {
                None
            };
            Ok((
                json!({
                    "action": eff,
                    "report": report,
                }),
                None,
                script,
            ))
        }
        "apply" => {
            let raw_model = req
                .model
                .as_deref()
                .ok_or_else(|| "Missing 'model' for apply action.".to_string())?;
            let valid_model = crate::hw_advisor::validate_advisor_model_apply(raw_model)?;
            let patch = crate::config_store::ConfigPatch {
                provider: Some("ollama".to_string()),
                model: Some(valid_model.clone()),
                ..Default::default()
            };
            let report = crate::hw_advisor::evaluate_models(&hw, &valid_model, &[], lang);
            let script = if req.speak {
                Some(crate::hw_advisor::build_hw_advisor_hub_script(&report, lang))
            } else {
                None
            };
            Ok((
                json!({
                    "action": "apply",
                    "applied_model": valid_model,
                    "report": report,
                }),
                Some(patch),
                script,
            ))
        }
        "preset" => {
            let pre_report = crate::hw_advisor::evaluate_models(&hw, current_model, &[], lang);
            let preset = pre_report.preset.clone();
            let patch = crate::config_store::ConfigPatch {
                provider: Some("ollama".to_string()),
                model: Some(preset.daily_model.clone()),
                router_model: Some(preset.router_model.clone()),
                coding_model: Some(preset.coding_model.clone()),
                reasoning_model: Some(preset.reasoning_model.clone()),
                ..Default::default()
            };
            let report = crate::hw_advisor::evaluate_models(&hw, &preset.daily_model, &[], lang);
            let script = if req.speak {
                Some(crate::hw_advisor::build_hw_advisor_hub_script(&report, lang))
            } else {
                None
            };
            Ok((
                json!({
                    "action": "preset",
                    "applied_preset": preset,
                    "report": report,
                }),
                Some(patch),
                script,
            ))
        }
        other => Err(format!(
            "Unsupported model advisor action '{other}'. Use status, hub, apply, or preset."
        )),
    }
}

pub fn execute_mcp_hub_action_with_dir(
    config_dir: &std::path::Path,
    default_lang: crate::i18n::UiLang,
    req: McpHubActionReq,
) -> Result<(Value, Option<String>), String> {
    let lang = req
        .lang
        .as_deref()
        .map(|s| match s.trim().to_ascii_lowercase().as_str() {
            "ko" | "kr" | "korean" => crate::i18n::UiLang::Ko,
            "ja" | "jp" | "japanese" => crate::i18n::UiLang::Ja,
            _ => crate::i18n::UiLang::En,
        })
        .unwrap_or(default_lang);
    let act = req.action.trim().to_ascii_lowercase();
    let eff = if act.is_empty() { "status" } else { act.as_str() };

    let mut script_opt: Option<String> = None;
    let mut extra: Option<(&'static str, Value)> = None;

    match eff {
        "status" | "hub" => {
            if eff == "hub" || req.speak {
                script_opt = Some(crate::mcp_client::build_mcp_hub_script(config_dir, lang));
            }
        }
        "add_server" | "register" => {
            let sid = req
                .server_id
                .as_deref()
                .ok_or_else(|| "Missing 'server_id'.".to_string())?;
            let url = req
                .url
                .as_deref()
                .ok_or_else(|| "Missing loopback 'url' (e.g. http://127.0.0.1:9900/mcp).".to_string())?;
            let entry = crate::mcp_client::add_or_update_server(
                config_dir,
                sid,
                req.name.as_deref(),
                url,
                req.allowed_tools,
                req.allow_write_tools,
            )?;
            extra = Some(("server", serde_json::to_value(&entry).unwrap_or_else(|_| json!({}))));
            if req.speak {
                script_opt = Some(crate::mcp_client::build_mcp_hub_script(config_dir, lang));
            }
        }
        "remove_server" => {
            let sid = req
                .server_id
                .as_deref()
                .ok_or_else(|| "Missing 'server_id'.".to_string())?;
            crate::mcp_client::remove_server(config_dir, sid)?;
            if req.speak {
                script_opt = Some(crate::mcp_client::build_mcp_hub_script(config_dir, lang));
            }
        }
        "toggle_server" => {
            let sid = req
                .server_id
                .as_deref()
                .ok_or_else(|| "Missing 'server_id'.".to_string())?;
            let entry = crate::mcp_client::toggle_server(config_dir, sid, req.enabled)?;
            extra = Some(("server", serde_json::to_value(&entry).unwrap_or_else(|_| json!({}))));
        }
        "discover" => {
            let sid = req
                .server_id
                .as_deref()
                .ok_or_else(|| "Missing 'server_id' for discover.".to_string())?;
            let (entry, discovered) = crate::mcp_client::discover_server_tools(config_dir, sid)?;
            extra = Some((
                "discovered",
                json!({
                    "server": entry,
                    "tool_count": discovered.len(),
                    "tools": discovered,
                }),
            ));
            if req.speak {
                script_opt = Some(crate::mcp_client::build_mcp_hub_script(config_dir, lang));
            }
        }
        "discover_all" => {
            let store = crate::mcp_client::load_mcp_hub_store(config_dir);
            let mut results = Vec::new();
            for s in store.servers.iter().filter(|s| s.enabled) {
                match crate::mcp_client::discover_server_tools(config_dir, &s.id) {
                    Ok((_, tools)) => results.push(json!({
                        "server_id": s.id,
                        "ok": true,
                        "tool_count": tools.len(),
                    })),
                    Err(err) => results.push(json!({
                        "server_id": s.id,
                        "ok": false,
                        "error": err,
                    })),
                }
            }
            extra = Some(("discovered_all", json!(results)));
            if req.speak {
                script_opt = Some(crate::mcp_client::build_mcp_hub_script(config_dir, lang));
            }
        }
        "allow_tool" | "deny_tool" => {
            let sid = req
                .server_id
                .as_deref()
                .ok_or_else(|| "Missing 'server_id'.".to_string())?;
            let tool = req
                .tool_name
                .as_deref()
                .ok_or_else(|| "Missing 'tool_name'.".to_string())?;
            let allow = eff == "allow_tool";
            let entry = crate::mcp_client::set_tool_whitelist(config_dir, sid, tool, allow)?;
            extra = Some(("server", serde_json::to_value(&entry).unwrap_or_else(|_| json!({}))));
        }
        "call_tool" => {
            let sid = req
                .server_id
                .as_deref()
                .ok_or_else(|| "Missing 'server_id'.".to_string())?;
            let tool = req
                .tool_name
                .as_deref()
                .ok_or_else(|| "Missing 'tool_name'.".to_string())?;
            let args = req.arguments.unwrap_or_else(|| json!({}));
            let (res, script) = crate::mcp_client::call_or_stage_tool(
                config_dir,
                sid,
                tool,
                args,
                req.force_approval,
                lang,
            )?;
            extra = Some(("call", serde_json::to_value(&res).unwrap_or_else(|_| json!({}))));
            script_opt = Some(script);
        }
        "approve" => {
            let (res, script) = crate::mcp_client::approve_staged_call(
                config_dir,
                req.call_id.as_deref(),
                lang,
            )?;
            let _ = crate::agent_secretary::resolve_pending_approval(
                true,
                false,
                Some(config_dir),
                lang,
            );
            extra = Some(("call", serde_json::to_value(&res).unwrap_or_else(|_| json!({}))));
            script_opt = Some(script);
        }
        "cancel" => {
            crate::mcp_client::clear_staged_call();
            let _ = crate::agent_secretary::cancel_active_mission(lang);
            if req.speak {
                script_opt = Some(crate::mcp_client::build_mcp_hub_script(config_dir, lang));
            }
        }
        other => {
            return Err(format!(
                "Invalid mcp_hub action '{other}' (expected status|hub|add_server|remove_server|toggle_server|discover|discover_all|allow_tool|deny_tool|call_tool|approve|cancel)"
            ));
        }
    }

    let mut val = crate::mcp_client::mcp_hub_status_json(config_dir);
    if let Some(m) = val.as_object_mut() {
        m.insert("action".to_string(), json!(eff));
        if let Some((k, v)) = extra {
            m.insert(k.to_string(), v);
        }
        if let Some(ref sc) = script_opt {
            m.insert("sakura_script".to_string(), json!(sc));
        }
    }
    Ok((val, script_opt))
}

pub fn execute_organizer_action_with_dir(
    config_dir: &std::path::Path,
    default_lang: crate::i18n::UiLang,
    req: OrganizeActionReq,
) -> Result<(Value, Option<String>), String> {
    let lang = req
        .lang
        .as_deref()
        .map(|s| match s.trim().to_ascii_lowercase().as_str() {
            "ko" | "kr" | "korean" => crate::i18n::UiLang::Ko,
            "ja" | "jp" | "japanese" => crate::i18n::UiLang::Ja,
            _ => crate::i18n::UiLang::En,
        })
        .unwrap_or(default_lang);
    let act = req.action.trim().to_ascii_lowercase();
    let eff = if act.is_empty() {
        if req.path.is_some() {
            "dry_run"
        } else {
            "status"
        }
    } else {
        act.as_str()
    };

    let mut script_opt: Option<String> = None;
    let mut extra: Option<(&'static str, Value)> = None;

    match eff {
        "status" | "history" | "hub" => {
            if eff == "hub" || req.speak {
                script_opt = Some(crate::folder_organizer::build_organizer_hub_script(
                    config_dir, lang,
                ));
            }
        }
        "dry_run" => {
            let raw_path = req
                .path
                .as_deref()
                .ok_or_else(|| "Missing 'path' (e.g. downloads, desktop, or subfolder path).".to_string())?;
            let target = crate::folder_organizer::resolve_user_target_dir(raw_path)?;
            let mode = match req.mode.as_deref() {
                Some(m) if !m.trim().is_empty() => crate::folder_organizer::OrganizeMode::parse(m)
                    .ok_or_else(|| format!("Invalid mode '{m}' (expected category|date_month)"))?,
                _ => crate::folder_organizer::OrganizeMode::Category,
            };
            let (plan, script) =
                crate::folder_organizer::stage_dry_run_on_chalkboard(&target, mode, lang)?;
            extra = Some((
                "plan",
                json!({
                    "plan_id": plan.plan_id,
                    "root_label": plan.root_label,
                    "mode": plan.mode.id(),
                    "move_count": plan.moves.len(),
                    "bucket_counts": plan.bucket_counts,
                    "skipped_hidden_or_sensitive": plan.skipped_hidden_or_sensitive,
                    "skipped_directories_or_links": plan.skipped_directories_or_links,
                }),
            ));
            script_opt = Some(script);
        }
        "apply" => {
            let (res, script) = crate::folder_organizer::apply_staged_plan(
                config_dir,
                req.plan_id.as_deref(),
                lang,
            )?;
            extra = Some(("applied", serde_json::to_value(&res).unwrap_or_else(|_| json!({}))));
            script_opt = Some(script);
        }
        "undo" => {
            let (res, script) =
                crate::folder_organizer::undo_batch(config_dir, req.batch_id.as_deref(), lang)?;
            extra = Some(("undone", serde_json::to_value(&res).unwrap_or_else(|_| json!({}))));
            script_opt = Some(script);
        }
        "cancel_plan" => {
            crate::folder_organizer::clear_staged_plan();
            let _ = crate::agent_secretary::cancel_active_mission(lang);
        }
        other => {
            return Err(format!(
                "Invalid organizer action '{other}' (expected status|hub|history|dry_run|apply|undo|cancel_plan)"
            ));
        }
    }

    let mut val = crate::folder_organizer::organizer_status_json(config_dir);
    if let Some(m) = val.as_object_mut() {
        m.insert("action".to_string(), json!(eff));
        if let Some((k, v)) = extra {
            m.insert(k.to_string(), v);
        }
        if let Some(ref sc) = script_opt {
            m.insert("sakura_script".to_string(), json!(sc));
        }
    }
    Ok((val, script_opt))
}

pub fn execute_routine_action_with_dir(
    config_dir: &std::path::Path,
    knowledge_folders: &[String],
    default_lang: crate::i18n::UiLang,
    req: RoutineActionReq,
    persist: bool,
) -> Result<(Value, Option<String>, bool), String> {
    let lang = req
        .lang
        .as_deref()
        .map(|s| match s.trim().to_ascii_lowercase().as_str() {
            "ko" | "kr" | "korean" => crate::i18n::UiLang::Ko,
            "ja" | "jp" | "japanese" => crate::i18n::UiLang::Ja,
            _ => crate::i18n::UiLang::En,
        })
        .unwrap_or(default_lang);
    let action = req.action.trim().to_ascii_lowercase();
    let eff_action = if action.is_empty() {
        "status"
    } else {
        action.as_str()
    };

    let mut store = crate::agent_routines::load_routine_store(config_dir);
    let mut script_opt: Option<String> = None;
    let mut extra_mission: Option<Value> = None;

    match eff_action {
        "status" | "hub" => {
            if eff_action == "hub" || req.speak {
                script_opt = Some(crate::agent_routines::build_routines_hub_script(&store, lang));
            }
        }
        "toggle_master" => {
            store.enabled = !store.enabled;
            if persist {
                crate::agent_routines::save_routine_store(config_dir, &store)?;
            }
            if req.speak {
                script_opt = Some(crate::agent_routines::build_routines_hub_script(&store, lang));
            }
        }
        "configure" => {
            if let Some(en) = req.enabled {
                if req.id.is_none() {
                    store.enabled = en;
                }
            }
            if let Some(ref raw_id) = req.id {
                let target = store
                    .routines
                    .iter_mut()
                    .find(|r| r.id.eq_ignore_ascii_case(raw_id.trim()))
                    .ok_or_else(|| format!("Routine '{raw_id}' not found."))?;
                if let Some(en) = req.enabled {
                    target.enabled = en;
                }
                if let Some(ref time_str) = req.time {
                    let (h, m) = crate::agent_routines::parse_hhmm(time_str)?;
                    target.hour = h;
                    target.minute = m;
                }
                if let Some(h) = req.hour {
                    crate::agent_routines::validate_hour_minute(h, target.minute)?;
                    target.hour = h;
                }
                if let Some(m) = req.minute {
                    crate::agent_routines::validate_hour_minute(target.hour, m)?;
                    target.minute = m;
                }
                if let Some(ref cad_raw) = req.cadence {
                    let cad = crate::agent_routines::RoutineCadence::parse(cad_raw).ok_or_else(
                        || {
                            format!(
                                "Invalid cadence '{cad_raw}' (expected daily|weekdays|weekly_mon..weekly_sun)"
                            )
                        },
                    )?;
                    target.cadence = cad;
                }
                if let Some(ref preset_raw) = req.preset {
                    let p = crate::agent_secretary::SecretaryPreset::parse(preset_raw)
                        .ok_or_else(|| format!("Invalid preset '{preset_raw}'"))?;
                    target.preset = p;
                }
                if let Some(ref title_raw) = req.title {
                    let clean = crate::agent_secretary::redact_agent_secrets(title_raw.trim());
                    if !clean.is_empty() {
                        target.title = clean.chars().take(64).collect();
                    }
                }
            } else if req.hour.is_some() || req.minute.is_some() || req.time.is_some() {
                return Err("Specify 'id' when changing routine schedule time.".to_string());
            }
            if persist {
                crate::agent_routines::save_routine_store(config_dir, &store)?;
            }
            if req.speak {
                script_opt = Some(crate::agent_routines::build_routines_hub_script(&store, lang));
            }
        }
        "toggle" => {
            let raw_id = req
                .id
                .as_deref()
                .ok_or_else(|| "Missing 'id' for toggle action.".to_string())?;
            let target = store
                .routines
                .iter_mut()
                .find(|r| r.id.eq_ignore_ascii_case(raw_id.trim()))
                .ok_or_else(|| format!("Routine '{raw_id}' not found."))?;
            target.enabled = !target.enabled;
            if persist {
                crate::agent_routines::save_routine_store(config_dir, &store)?;
            }
            if req.speak {
                script_opt = Some(crate::agent_routines::build_routines_hub_script(&store, lang));
            }
        }
        "run_now" => {
            let raw_id = req
                .id
                .as_deref()
                .unwrap_or("morning_routine");
            let (updated, snap, script) = crate::agent_routines::execute_routine_by_id(
                config_dir,
                raw_id,
                "manual",
                req.clipboard_text.as_deref(),
                knowledge_folders,
                lang,
                persist,
            )?;
            store = updated;
            extra_mission = Some(crate::agent_secretary::agent_snapshot_json(&snap));
            script_opt = Some(script);
        }
        "add_custom" => {
            if store.routines.len() >= crate::agent_routines::MAX_ROUTINES {
                return Err(format!(
                    "Maximum routines ({}) reached.",
                    crate::agent_routines::MAX_ROUTINES
                ));
            }
            let raw_id = req
                .id
                .as_deref()
                .ok_or_else(|| "Missing 'id' for add_custom.".to_string())?;
            let id = crate::agent_routines::sanitize_routine_id(raw_id)?;
            if store.routines.iter().any(|r| r.id == id) {
                return Err(format!("Routine '{id}' already exists."));
            }
            let preset_raw = req.preset.as_deref().unwrap_or("knowledge_audit");
            let preset = crate::agent_secretary::SecretaryPreset::parse(preset_raw)
                .ok_or_else(|| format!("Invalid preset '{preset_raw}'"))?;
            let cad_raw = req.cadence.as_deref().unwrap_or("weekdays");
            let cadence = crate::agent_routines::RoutineCadence::parse(cad_raw)
                .ok_or_else(|| format!("Invalid cadence '{cad_raw}'"))?;
            let (hour, minute) = if let Some(ref t) = req.time {
                crate::agent_routines::parse_hhmm(t)?
            } else {
                let h = req.hour.unwrap_or(9);
                let m = req.minute.unwrap_or(0);
                crate::agent_routines::validate_hour_minute(h, m)?;
                (h, m)
            };
            let title = req
                .title
                .as_deref()
                .map(|s| crate::agent_secretary::redact_agent_secrets(s.trim()))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| preset.title(lang).to_string())
                .chars()
                .take(64)
                .collect();
            store.routines.push(crate::agent_routines::ScheduledRoutine {
                id,
                title,
                preset,
                cadence,
                hour,
                minute,
                enabled: req.enabled.unwrap_or(true),
                builtin: false,
                last_run_date: None,
                last_run_status: None,
            });
            if persist {
                crate::agent_routines::save_routine_store(config_dir, &store)?;
            }
        }
        "remove_custom" => {
            let raw_id = req
                .id
                .as_deref()
                .ok_or_else(|| "Missing 'id' for remove_custom.".to_string())?;
            let pos = store
                .routines
                .iter()
                .position(|r| r.id.eq_ignore_ascii_case(raw_id.trim()))
                .ok_or_else(|| format!("Routine '{raw_id}' not found."))?;
            if store.routines[pos].builtin {
                return Err(format!(
                    "Built-in routine '{}' cannot be removed (disable it instead).",
                    store.routines[pos].id
                ));
            }
            store.routines.remove(pos);
            if persist {
                crate::agent_routines::save_routine_store(config_dir, &store)?;
            }
        }
        "reset_defaults" => {
            store = crate::agent_routines::RoutineStoreData::default();
            if persist {
                crate::agent_routines::save_routine_store(config_dir, &store)?;
            }
        }
        other => {
            return Err(format!(
                "Invalid routine action '{other}' (expected status|hub|configure|toggle_master|toggle|run_now|add_custom|remove_custom|reset_defaults)"
            ));
        }
    }

    let mut val = crate::agent_routines::routine_store_json(&store, lang);
    if let Some(m) = val.as_object_mut() {
        m.insert("action".to_string(), json!(eff_action));
        if let Some(mission) = extra_mission {
            m.insert("agent".to_string(), mission);
        }
        if let Some(ref sc) = script_opt {
            m.insert("sakura_script".to_string(), json!(sc));
        }
    }
    let master_enabled = store.enabled;
    Ok((val, script_opt, master_enabled))
}

pub fn execute_agent_action_with_dir(
    config_dir: &std::path::Path,
    knowledge_folders: &[String],
    default_lang: crate::i18n::UiLang,
    req: AgentActionReq,
) -> Result<(Value, Option<String>), String> {
    let lang = req
        .lang
        .as_deref()
        .map(|s| match s.trim().to_ascii_lowercase().as_str() {
            "ko" | "kr" | "korean" => crate::i18n::UiLang::Ko,
            "ja" | "jp" | "japanese" => crate::i18n::UiLang::Ja,
            _ => crate::i18n::UiLang::En,
        })
        .unwrap_or(default_lang);
    let action = req.action.trim().to_ascii_lowercase();
    let eff_action = if action.is_empty() {
        if req.preset.is_some() {
            "preset"
        } else if req.title.is_some() {
            "start"
        } else {
            "status"
        }
    } else {
        action.as_str()
    };

    let (snap, emit_script) = match eff_action {
        "status" | "board" | "open_board" | "close_board" | "toggle_board" | "engineer_mode" => {
            (crate::agent_secretary::current_agent_snapshot(), false)
        }
        "preset" => {
            let raw = req
                .preset
                .as_deref()
                .ok_or_else(|| "Missing 'preset' (morning_prep|clipboard_triage|knowledge_audit|daily_wrapup)".to_string())?;
            let preset = crate::agent_secretary::SecretaryPreset::parse(raw).ok_or_else(|| {
                format!("Invalid preset '{raw}' (expected morning_prep|clipboard_triage|knowledge_audit|daily_wrapup)")
            })?;
            let snap = crate::agent_secretary::run_secretary_preset(
                preset,
                config_dir,
                req.clipboard_text.as_deref(),
                knowledge_folders,
                lang,
            );
            (snap, true)
        }
        "start" => {
            let title = req.title.as_deref().unwrap_or("Secretary Mission");
            let perm = match req
                .permission
                .as_deref()
                .unwrap_or("read_only")
                .trim()
                .to_ascii_lowercase()
                .as_str()
            {
                "write" | "write_local" => crate::agent_secretary::StepPermission::WriteLocal,
                "external" | "external_call" => crate::agent_secretary::StepPermission::ExternalCall,
                _ => crate::agent_secretary::StepPermission::ReadOnly,
            };
            let snap = crate::agent_secretary::start_custom_mission(
                title,
                &req.steps,
                perm,
                req.action_key.as_deref(),
                lang,
            );
            (snap, true)
        }
        "update_step" => {
            let step_id = req
                .step_id
                .ok_or_else(|| "Missing 'step_id' for update_step".to_string())?;
            let status_raw = req.status.as_deref().unwrap_or("done");
            let status = crate::agent_secretary::StepStatus::parse(status_raw).ok_or_else(|| {
                format!("Invalid step status '{status_raw}' (expected pending|running|waiting_approval|done|skipped|failed)")
            })?;
            let snap = crate::agent_secretary::update_mission_step(
                step_id,
                status,
                req.result.as_deref(),
            )?;
            (snap, false)
        }
        "request_approval" => {
            let step_id = req.step_id.unwrap_or(1);
            let key = req.action_key.as_deref().unwrap_or("custom_write");
            let summary = req.summary.as_deref().unwrap_or("Execute gated action");
            let perm = match req
                .permission
                .as_deref()
                .unwrap_or("write_local")
                .trim()
                .to_ascii_lowercase()
                .as_str()
            {
                "read_only" | "read" => crate::agent_secretary::StepPermission::ReadOnly,
                "external" | "external_call" => crate::agent_secretary::StepPermission::ExternalCall,
                _ => crate::agent_secretary::StepPermission::WriteLocal,
            };
            let parsed_preview_lines: Vec<crate::agent_secretary::ApprovalDiffLine> = req
                .preview_lines
                .iter()
                .filter_map(|raw| crate::agent_secretary::ApprovalDiffLine::parse(raw))
                .collect();
            let snap = crate::agent_secretary::request_step_approval_with_preview(
                step_id,
                key,
                summary,
                perm,
                req.result.as_deref(),
                parsed_preview_lines,
                req.reversible.unwrap_or(false),
                req.target_scope.as_deref(),
            )?;
            (snap, true)
        }
        "inspect_approval" => {
            let snap = crate::agent_secretary::current_agent_snapshot();
            let mut val = crate::agent_secretary::pending_approval_json(&snap, lang);
            let script_opt = if req.speak {
                let script =
                    crate::agent_secretary::build_approval_inspect_balloon_script(&snap, lang);
                if let Some(m) = val.as_object_mut() {
                    m.insert("script".to_string(), json!(script));
                }
                Some(script)
            } else {
                None
            };
            if let Some(m) = val.as_object_mut() {
                m.insert("action".to_string(), json!("inspect_approval"));
            }
            return Ok((val, script_opt));
        }
        "approve" => {
            let snap = crate::agent_secretary::resolve_pending_approval(
                true,
                req.allow_always,
                Some(config_dir),
                lang,
            )?;
            (snap, true)
        }
        "approve_always" => {
            let snap = crate::agent_secretary::resolve_pending_approval(
                true,
                true,
                Some(config_dir),
                lang,
            )?;
            (snap, true)
        }
        "reject" => {
            let snap = crate::agent_secretary::resolve_pending_approval(
                false,
                false,
                Some(config_dir),
                lang,
            )?;
            (snap, true)
        }
        "cancel" => {
            let snap = crate::agent_secretary::cancel_active_mission(lang);
            (snap, true)
        }
        "clear_policy" => {
            let snap = crate::agent_secretary::clear_always_allowed_policy(req.action_key.as_deref());
            (snap, false)
        }
        "history" => {
            let snap = crate::agent_secretary::current_agent_snapshot();
            let mut val = crate::agent_secretary::agent_snapshot_json(&snap);
            let script_opt = if req.speak {
                let script = crate::agent_secretary::build_mission_history_balloon_script(lang);
                if let Some(m) = val.as_object_mut() {
                    m.insert("script".to_string(), json!(script));
                }
                Some(script)
            } else {
                None
            };
            if let Some(m) = val.as_object_mut() {
                m.insert("action".to_string(), json!("history"));
            }
            return Ok((val, script_opt));
        }
        "select_history" => {
            let snap = crate::agent_secretary::select_mission_history(req.history_index)?;
            (snap, false)
        }
        "step_history" => {
            let delta = req.delta.unwrap_or(1);
            let snap = crate::agent_secretary::step_mission_history(delta);
            (snap, false)
        }
        "clear_history" => {
            let snap = crate::agent_secretary::clear_mission_history();
            (snap, false)
        }
        other => {
            return Err(format!(
                "Invalid agent action '{other}' (expected status|preset|start|update_step|request_approval|inspect_approval|approve|approve_always|reject|cancel|clear_policy|history|select_history|step_history|clear_history|open_board|close_board|toggle_board|engineer_mode)"
            ));
        }
    };

    let mut val = crate::agent_secretary::agent_snapshot_json(&snap);
    let script_opt = if emit_script || req.speak {
        let script = crate::agent_secretary::build_mission_report_script(&snap, lang);
        if let Some(m) = val.as_object_mut() {
            m.insert("script".to_string(), json!(script));
        }
        Some(script)
    } else {
        None
    };
    if let Some(m) = val.as_object_mut() {
        m.insert("action".to_string(), json!(eff_action));
    }
    Ok((val, script_opt))
}

pub fn execute_wellness_action_with_dir(
    config_dir: &std::path::Path,
    shell_id: &str,
    cur_enabled: bool,
    cur_interval_min: u32,
    default_lang: crate::i18n::UiLang,
    req: WellnessActionReq,
    persist: bool,
) -> Result<(Value, Option<bool>, Option<u32>), String> {
    if let Some(iv) = req.interval_min {
        if !(crate::wellness_guard::MIN_WELLNESS_INTERVAL_MIN
            ..=crate::wellness_guard::MAX_WELLNESS_INTERVAL_MIN)
            .contains(&iv)
        {
            return Err(format!(
                "Invalid wellness interval_min '{iv}' (expected {}..={})",
                crate::wellness_guard::MIN_WELLNESS_INTERVAL_MIN,
                crate::wellness_guard::MAX_WELLNESS_INTERVAL_MIN
            ));
        }
    }
    let lang = match req.lang.as_deref().map(str::trim) {
        Some("ja") => crate::i18n::UiLang::Ja,
        Some("ko") => crate::i18n::UiLang::Ko,
        Some("en") => crate::i18n::UiLang::En,
        _ => default_lang,
    };
    let eff_enabled = req.enabled.unwrap_or(cur_enabled);
    let eff_interval = req.interval_min.unwrap_or(cur_interval_min);
    let act = req.action.trim().to_ascii_lowercase();
    match act.as_str() {
        "" | "status" => {
            let sum = crate::wellness_guard::get_wellness_summary(
                config_dir,
                eff_enabled,
                eff_interval,
            );
            Ok((
                crate::wellness_guard::wellness_summary_json(&sum),
                req.enabled,
                req.interval_min,
            ))
        }
        "configure" | "toggle" => {
            let next_en = if act == "toggle" && req.enabled.is_none() {
                !cur_enabled
            } else {
                eff_enabled
            };
            let sum =
                crate::wellness_guard::get_wellness_summary(config_dir, next_en, eff_interval);
            let script =
                crate::wellness_guard::build_wellness_nudge_script(&sum, sum.next_kind, lang);
            let mut val = crate::wellness_guard::wellness_summary_json(&sum);
            if let Some(m) = val.as_object_mut() {
                m.insert("sakura_script".to_string(), json!(script));
            }
            Ok((val, Some(next_en), req.interval_min))
        }
        "nudge" | "now" => {
            let sum = crate::wellness_guard::get_wellness_summary(
                config_dir,
                eff_enabled,
                eff_interval,
            );
            let kind = match req.kind.as_deref() {
                Some(raw) if !raw.trim().is_empty() => crate::wellness_guard::WellnessKind::parse(raw)
                    .ok_or_else(|| {
                        format!(
                            "Invalid wellness kind '{raw}' (expected eye_rest|hydrate|stretch)"
                        )
                    })?,
                _ => sum.next_kind,
            };
            let script = crate::wellness_guard::build_wellness_nudge_script(&sum, kind, lang);
            let mut val = crate::wellness_guard::wellness_summary_json(&sum);
            if let Some(m) = val.as_object_mut() {
                m.insert("kind".to_string(), json!(kind.id()));
                m.insert("sakura_script".to_string(), json!(script));
            }
            Ok((val, req.enabled, req.interval_min))
        }
        "complete" | "done" => {
            let cur_sum = crate::wellness_guard::get_wellness_summary(
                config_dir,
                eff_enabled,
                eff_interval,
            );
            let kind = match req.kind.as_deref() {
                Some(raw) if !raw.trim().is_empty() => crate::wellness_guard::WellnessKind::parse(raw)
                    .ok_or_else(|| {
                        format!(
                            "Invalid wellness kind '{raw}' (expected eye_rest|hydrate|stretch)"
                        )
                    })?,
                _ => cur_sum.next_kind,
            };
            let sum = crate::wellness_guard::record_wellness_completion(
                config_dir,
                kind,
                eff_enabled,
                eff_interval,
                persist,
            );
            let (_, xp_gain, _) = crate::bond_games::record_bond_event(
                config_dir,
                shell_id,
                crate::bond_games::BondEventKind::Pet,
                lang,
                persist,
            );
            let script =
                crate::wellness_guard::build_wellness_done_script(&sum, kind, xp_gain, lang);
            let mut val = crate::wellness_guard::wellness_summary_json(&sum);
            if let Some(m) = val.as_object_mut() {
                m.insert("completed_kind".to_string(), json!(kind.id()));
                m.insert("bond_xp_gain".to_string(), json!(xp_gain));
                m.insert("sakura_script".to_string(), json!(script));
            }
            Ok((val, req.enabled, req.interval_min))
        }
        "snooze" => {
            let sum = crate::wellness_guard::record_wellness_snooze(
                config_dir,
                eff_enabled,
                eff_interval,
                persist,
            );
            let mut val = crate::wellness_guard::wellness_summary_json(&sum);
            if let Some(m) = val.as_object_mut() {
                m.insert("snooze_minutes".to_string(), json!(5));
            }
            Ok((val, req.enabled, req.interval_min))
        }
        "reset_today" => {
            let sum = crate::wellness_guard::reset_today_wellness(
                config_dir,
                eff_enabled,
                eff_interval,
                persist,
            );
            Ok((
                crate::wellness_guard::wellness_summary_json(&sum),
                req.enabled,
                req.interval_min,
            ))
        }
        other => Err(format!(
            "Invalid wellness action '{other}' (expected status|configure|toggle|nudge|complete|snooze|reset_today)"
        )),
    }
}

pub fn execute_slash_command_on_backend<B: ServerBackend + ?Sized>(
    backend: &B,
    req: SlashCommandReq,
    default_lang: crate::i18n::UiLang,
) -> Result<Value, String> {
    let raw = req.command.trim();
    let Some(parsed) = crate::slash_commands::parse_slash_command(raw) else {
        return Err("Slash command must start with '/' (e.g., '/help' or '/pomo start')".to_string());
    };
    let lang = match req.lang.as_deref().map(str::trim) {
        Some("ja") => crate::i18n::UiLang::Ja,
        Some("ko") => crate::i18n::UiLang::Ko,
        Some("en") => crate::i18n::UiLang::En,
        _ => default_lang,
    };
    if !parsed.known {
        let safe = crate::slash_commands::sanitize_sakura_echo(&parsed.command, 32);
        return Err(format!("Unknown slash command '/{safe}' (try /help)"));
    }
    if req.dry_run {
        let def = crate::slash_commands::find_command_exact(&parsed.command);
        return Ok(json!({
            "dry_run": true,
            "command": parsed.command,
            "args": parsed.args,
            "usage": def.map(|d| d.usage(lang)).unwrap_or(""),
            "description": def.map(|d| d.desc(lang)).unwrap_or(""),
        }));
    }
    let result = match parsed.command.as_str() {
        "help" => {
            let mut cat = crate::slash_commands::catalog_json(lang);
            if let Some(m) = cat.as_object_mut() {
                m.insert(
                    "sakura_script".to_string(),
                    json!(crate::slash_commands::build_slash_palette_script(lang)),
                );
            }
            cat
        }
        "pomo" => {
            let act = if parsed.args.is_empty() {
                "toggle".to_string()
            } else {
                parsed.args.split_whitespace().next().unwrap_or("toggle").to_string()
            };
            backend.on_focus_action(FocusActionReq {
                action: Some(act),
                ..Default::default()
            })?
        }
        "ambient" => {
            let arg = parsed.args.trim().to_ascii_lowercase();
            let (action, preset) = if arg.is_empty() {
                ("toggle".to_string(), None)
            } else if arg == "stop" || arg == "off" {
                ("stop".to_string(), None)
            } else if arg == "start" || arg == "on" || arg == "toggle" || arg == "status" {
                (arg, None)
            } else {
                let norm = match arg.as_str() {
                    "brown" => "brown_noise",
                    "lofi" => "lofi_drone",
                    other => other,
                };
                ("start".to_string(), Some(norm.to_string()))
            };
            backend.on_ambient_action(AmbientActionReq {
                action,
                preset,
                volume: None,
                sync_pomodoro: None,
                dry_run: false,
            })?
        }
        "brief" => backend.on_briefing_action(BriefingActionReq {
            action: Some(if req.speak { "speak" } else { "preview" }.to_string()),
            lang: req.lang.clone(),
        })?,
        "memo" => {
            if parsed.args.is_empty() {
                backend.get_memos()
            } else {
                if crate::accessory_utils::sanitize_clipboard_for_ai(&parsed.args).is_err() {
                    return Err("Refused to save sensitive secret/credential into sticky memo.".to_string());
                }
                backend.on_memo_action(MemoActionReq {
                    action: Some("add".to_string()),
                    text: Some(parsed.args.clone()),
                    id: None,
                })?
            }
        }
        "capture" => {
            if parsed.args.is_empty() {
                return Err("Provide text after /capture (or trigger from GUI for clipboard capture).".to_string());
            }
            backend.on_capture_action(CaptureReq {
                text: Some(parsed.args.clone()),
                target: Some("auto".to_string()),
                title: None,
                dry_run: false,
            })?
        }
        "diary" => backend.get_diary(),
        "bond" => {
            let sub = parsed
                .args
                .split_whitespace()
                .next()
                .unwrap_or("status")
                .to_ascii_lowercase();
            let (action, choice) = match sub.as_str() {
                "" | "hub" | "status" => ("status".to_string(), None),
                "treat" | "pet" => (sub, None),
                "quiz" | "quiz_next" => ("quiz_next".to_string(), None),
                "rps" => {
                    let mv = parsed.args.split_whitespace().nth(1).unwrap_or("rock");
                    ("rps".to_string(), Some(mv.to_string()))
                }
                "rock" | "paper" | "scissors" => ("rps".to_string(), Some(sub)),
                other => return Err(format!("Invalid /bond subcommand '{other}' (expected hub|treat|pet|rps|quiz)")),
            };
            backend.on_bond_action(BondActionReq {
                action,
                choice,
                quiz_id: None,
                choice_idx: None,
                shell_id: None,
                lang: req.lang.clone(),
                speak: req.speak,
            })?
        }
        "backlog" => {
            if parsed.args.is_empty() {
                backend.get_backlog()
            } else {
                backend.on_backlog_action(BacklogActionReq {
                    action: "search".to_string(),
                    query: Some(parsed.args.clone()),
                    pinned_only: Some(false),
                    limit: Some(10),
                    ..Default::default()
                })?
            }
        }
        "pins" => backend.on_backlog_action(BacklogActionReq {
            action: "list".to_string(),
            query: None,
            pinned_only: Some(true),
            limit: Some(20),
            ..Default::default()
        })?,
        "calendar" => backend.get_calendar(),
        "quiet" => {
            let cur = backend
                .get_settings()
                .get("quiet_mode")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let next = match parsed.args.trim().to_ascii_lowercase().as_str() {
                "on" | "true" | "1" => true,
                "off" | "false" | "0" => false,
                "" | "toggle" => !cur,
                other => return Err(format!("Invalid /quiet argument '{other}' (expected on|off|toggle)")),
            };
            backend.on_update_settings(SettingsPatchReq {
                quiet_mode: Some(next),
                ..Default::default()
            })?
        }
        "settings" => backend.get_settings(),
        "wellness" => {
            let sub = parsed
                .args
                .split_whitespace()
                .next()
                .unwrap_or("nudge")
                .to_ascii_lowercase();
            let (action, enabled) = match sub.as_str() {
                "on" => ("configure".to_string(), Some(true)),
                "off" => ("configure".to_string(), Some(false)),
                "toggle" => ("toggle".to_string(), None),
                "done" | "complete" => ("complete".to_string(), None),
                "snooze" => ("snooze".to_string(), None),
                "stats" | "status" => ("status".to_string(), None),
                _ => ("nudge".to_string(), None),
            };
            backend.on_wellness_action(WellnessActionReq {
                action,
                kind: None,
                enabled,
                interval_min: None,
                lang: req.lang.clone(),
                speak: req.speak,
            })?
        }
        "do" => {
            let trimmed = parsed.args.trim();
            let first_tok = trimmed
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            let agent_req = if trimmed.is_empty()
                || matches!(first_tok.as_str(), "board" | "open" | "칠판" | "黒板")
            {
                AgentActionReq {
                    action: "open_board".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            } else if matches!(first_tok.as_str(), "policy" | "audit" | "security" | "정책" | "보안" | "감사" | "ポリシー" | "監査") {
                return Ok(json!({
                    "command": "policy",
                    "args": first_tok,
                    "result": backend.on_agent_security_action(AgentSecurityActionReq {
                        action: "hub".to_string(),
                        lang: req.lang.clone(),
                        speak: true,
                        ..Default::default()
                    })?,
                }));
            } else if matches!(
                first_tok.as_str(),
                "risk" | "preview" | "diff" | "위험" | "미리보기" | "リスク" | "プレビュー"
            ) {
                AgentActionReq {
                    action: "inspect_approval".to_string(),
                    lang: req.lang.clone(),
                    speak: true,
                    ..Default::default()
                }
            } else if matches!(first_tok.as_str(), "history" | "hist" | "log" | "이력" | "履歴") {
                AgentActionReq {
                    action: "history".to_string(),
                    lang: req.lang.clone(),
                    speak: true,
                    ..Default::default()
                }
            } else if matches!(first_tok.as_str(), "approve" | "allow" | "ok" | "허용" | "許可") {
                AgentActionReq {
                    action: "approve".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            } else if matches!(first_tok.as_str(), "always" | "approve_always") {
                AgentActionReq {
                    action: "approve_always".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            } else if matches!(first_tok.as_str(), "reject" | "deny" | "no" | "거절" | "却下") {
                AgentActionReq {
                    action: "reject".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            } else if matches!(first_tok.as_str(), "cancel" | "stop" | "취소" | "中止") {
                AgentActionReq {
                    action: "cancel".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            } else if matches!(first_tok.as_str(), "engineer" | "helmet" | "엔지니어" | "安全帽") {
                AgentActionReq {
                    action: "engineer_mode".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            } else if let Some(preset) = crate::agent_secretary::SecretaryPreset::parse(&first_tok) {
                AgentActionReq {
                    action: "preset".to_string(),
                    preset: Some(preset.id().to_string()),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            } else {
                AgentActionReq {
                    action: "start".to_string(),
                    title: Some(trimmed.to_string()),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            };
            backend.on_agent_action(agent_req)?
        }
        "routine" => {
            let mut parts = parsed.args.split_whitespace();
            let sub = parts.next().unwrap_or("hub").to_ascii_lowercase();
            let r_req = match sub.as_str() {
                "on" | "enable" | "켜기" => RoutineActionReq {
                    action: "configure".to_string(),
                    enabled: Some(true),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "off" | "disable" | "끄기" => RoutineActionReq {
                    action: "configure".to_string(),
                    enabled: Some(false),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "run" | "exec" | "실행" | "実行" => RoutineActionReq {
                    action: "run_now".to_string(),
                    id: parts.next().map(String::from),
                    lang: req.lang.clone(),
                    speak: true,
                    ..Default::default()
                },
                "toggle" | "토글" => {
                    let id_opt = parts.next().map(String::from);
                    RoutineActionReq {
                        action: if id_opt.is_some() {
                            "toggle".to_string()
                        } else {
                            "toggle_master".to_string()
                        },
                        id: id_opt,
                        lang: req.lang.clone(),
                        speak: req.speak,
                        ..Default::default()
                    }
                }
                "set" | "time" | "설정" => RoutineActionReq {
                    action: "configure".to_string(),
                    id: parts.next().map(String::from),
                    time: parts.next().map(String::from),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "status" | "list" => RoutineActionReq {
                    action: "status".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                _ => RoutineActionReq {
                    action: "hub".to_string(),
                    lang: req.lang.clone(),
                    speak: true,
                    ..Default::default()
                },
            };
            backend.on_routine_action(r_req)?
        }
        "organize" => {
            let mut parts = parsed.args.split_whitespace();
            let first = parts.next().unwrap_or("").trim();
            let low = first.to_ascii_lowercase();
            let o_req = if first.is_empty() || matches!(low.as_str(), "hub" | "menu") {
                OrganizeActionReq {
                    action: "hub".to_string(),
                    lang: req.lang.clone(),
                    speak: true,
                    ..Default::default()
                }
            } else if matches!(low.as_str(), "apply" | "confirm" | "approve" | "실행" | "承認") {
                OrganizeActionReq {
                    action: "apply".to_string(),
                    plan_id: parts.next().map(String::from),
                    lang: req.lang.clone(),
                    speak: true,
                    ..Default::default()
                }
            } else if matches!(low.as_str(), "undo" | "rollback" | "원복" | "元に戻す") {
                OrganizeActionReq {
                    action: "undo".to_string(),
                    batch_id: parts.next().map(String::from),
                    lang: req.lang.clone(),
                    speak: true,
                    ..Default::default()
                }
            } else if matches!(low.as_str(), "history" | "status" | "이력" | "履歴") {
                OrganizeActionReq {
                    action: "history".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            } else if matches!(low.as_str(), "cancel" | "취소" | "中止") {
                OrganizeActionReq {
                    action: "cancel_plan".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            } else {
                OrganizeActionReq {
                    action: "dry_run".to_string(),
                    path: Some(first.to_string()),
                    mode: parts.next().map(String::from),
                    lang: req.lang.clone(),
                    speak: true,
                    ..Default::default()
                }
            };
            backend.on_organizer_action(o_req)?
        }
        "mcp" => {
            let mut parts = parsed.args.split_whitespace();
            let first = parts.next().unwrap_or("").trim();
            let low = first.to_ascii_lowercase();
            let m_req = if first.is_empty() || matches!(low.as_str(), "hub" | "status" | "list") {
                McpHubActionReq {
                    action: "hub".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            } else if matches!(low.as_str(), "discover" | "scan" | "탐색" | "探索") {
                if let Some(sid) = parts.next() {
                    McpHubActionReq {
                        action: "discover".to_string(),
                        server_id: Some(sid.to_string()),
                        lang: req.lang.clone(),
                        speak: req.speak,
                        ..Default::default()
                    }
                } else {
                    McpHubActionReq {
                        action: "discover_all".to_string(),
                        lang: req.lang.clone(),
                        speak: req.speak,
                        ..Default::default()
                    }
                }
            } else if matches!(low.as_str(), "approve" | "confirm" | "승인" | "承認") {
                McpHubActionReq {
                    action: "approve".to_string(),
                    call_id: parts.next().map(String::from),
                    lang: req.lang.clone(),
                    speak: true,
                    ..Default::default()
                }
            } else if matches!(low.as_str(), "cancel" | "reject" | "취소" | "中止") {
                McpHubActionReq {
                    action: "cancel".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            } else if low == "add" {
                let sid = parts
                    .next()
                    .ok_or_else(|| "Usage: /mcp add <server_id> <http://127.0.0.1:PORT/mcp>".to_string())?;
                let url = parts
                    .next()
                    .ok_or_else(|| "Usage: /mcp add <server_id> <http://127.0.0.1:PORT/mcp>".to_string())?;
                McpHubActionReq {
                    action: "add_server".to_string(),
                    server_id: Some(sid.to_string()),
                    url: Some(url.to_string()),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            } else if matches!(low.as_str(), "allow" | "deny") {
                let sid = parts
                    .next()
                    .ok_or_else(|| "Usage: /mcp allow|deny <server_id> <tool_name>".to_string())?;
                let tool = parts
                    .next()
                    .ok_or_else(|| "Usage: /mcp allow|deny <server_id> <tool_name>".to_string())?;
                McpHubActionReq {
                    action: if low == "allow" {
                        "allow_tool".to_string()
                    } else {
                        "deny_tool".to_string()
                    },
                    server_id: Some(sid.to_string()),
                    tool_name: Some(tool.to_string()),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            } else if low == "call" {
                let sid = parts
                    .next()
                    .ok_or_else(|| "Usage: /mcp call <server_id> <tool_name> [json_args]".to_string())?;
                let tool = parts
                    .next()
                    .ok_or_else(|| "Usage: /mcp call <server_id> <tool_name> [json_args]".to_string())?;
                let rest: Vec<&str> = parts.collect();
                let args_val = if rest.is_empty() {
                    Some(json!({}))
                } else {
                    let raw = rest.join(" ");
                    Some(
                        serde_json::from_str::<Value>(&raw)
                            .map_err(|e| format!("Invalid JSON arguments for /mcp call: {e}"))?,
                    )
                };
                McpHubActionReq {
                    action: "call_tool".to_string(),
                    server_id: Some(sid.to_string()),
                    tool_name: Some(tool.to_string()),
                    arguments: args_val,
                    lang: req.lang.clone(),
                    speak: true,
                    ..Default::default()
                }
            } else {
                McpHubActionReq {
                    action: "hub".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            };
            backend.on_mcp_hub_action(m_req)?
        }
        "models" => {
            let trimmed = parsed.args.trim();
            let low = trimmed.to_ascii_lowercase();
            let mut parts = trimmed.split_whitespace();
            let sub = parts.next().unwrap_or("").to_ascii_lowercase();
            let m_req = if sub == "preset" || sub == "auto" {
                ModelAdvisorActionReq {
                    action: "preset".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            } else if sub == "apply" || sub == "set" || sub == "use" {
                let target = parts
                    .next()
                    .ok_or_else(|| "Usage: /models apply <model_id>".to_string())?;
                ModelAdvisorActionReq {
                    action: "apply".to_string(),
                    model: Some(target.to_string()),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            } else if low == "status" {
                ModelAdvisorActionReq {
                    action: "status".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            } else {
                ModelAdvisorActionReq {
                    action: "hub".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            };
            backend.on_model_advisor_action(m_req)?
        }
        "policy" => {
            let mut parts = parsed.args.split_whitespace();
            let sub = parts.next().unwrap_or("hub").to_ascii_lowercase();
            let rest: String = parts.collect::<Vec<_>>().join(" ");
            let sec_req = match sub.as_str() {
                "board" | "칠판" | "黒板" => AgentSecurityActionReq {
                    action: "board".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "audit" | "log" | "감사" | "監査" => AgentSecurityActionReq {
                    action: "audit".to_string(),
                    decision: if rest.is_empty() { None } else { Some(rest) },
                    lang: req.lang.clone(),
                    speak: true,
                    ..Default::default()
                },
                "revoke" | "rm" | "remove" | "해제" | "解除" => AgentSecurityActionReq {
                    action: "revoke".to_string(),
                    action_key: if rest.is_empty() { None } else { Some(rest) },
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "clear" | "reset" | "전체해제" | "全解除" => AgentSecurityActionReq {
                    action: "clear_policies".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "clear_audit" => AgentSecurityActionReq {
                    action: "clear_audit".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "export" | "md" | "markdown" => AgentSecurityActionReq {
                    action: "export_markdown".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                _ => AgentSecurityActionReq {
                    action: "hub".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
            };
            backend.on_agent_security_action(sec_req)?
        }
        "prompt" => {
            let trimmed = parsed.args.trim();
            let mut parts = trimmed.split_whitespace();
            let sub = parts.next().unwrap_or("hub").to_ascii_lowercase();
            let p_req = match sub.as_str() {
                "list" | "status" | "목록" | "一覧" => PromptActionReq {
                    action: "list".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "run" | "render" | "copy" | "실행" | "복사" | "実行" => {
                    let id = parts.next().map(String::from);
                    let rest: String = parts.collect::<Vec<_>>().join(" ");
                    PromptActionReq {
                        action: if sub == "render" { "render" } else { "run" }.to_string(),
                        id,
                        input: if rest.is_empty() { None } else { Some(rest) },
                        copy_only: sub == "copy" || sub == "복사",
                        lang: req.lang.clone(),
                        speak: req.speak,
                        ..Default::default()
                    }
                }
                "add" | "upsert" | "save" | "추가" | "追加" => {
                    let after_sub = trimmed
                        .split_once(char::is_whitespace)
                        .map(|(_, r)| r.trim())
                        .unwrap_or("");
                    let (head, body) = after_sub
                        .split_once("::")
                        .map(|(h, b)| (h.trim(), b.trim()))
                        .unwrap_or((after_sub, ""));
                    let mut h_parts = head.split_whitespace();
                    let id = h_parts.next().map(String::from);
                    let title_str: String = h_parts.collect::<Vec<_>>().join(" ");
                    PromptActionReq {
                        action: "upsert".to_string(),
                        id,
                        title: if title_str.is_empty() {
                            None
                        } else {
                            Some(title_str)
                        },
                        body: if body.is_empty() {
                            None
                        } else {
                            Some(body.to_string())
                        },
                        lang: req.lang.clone(),
                        speak: req.speak,
                        ..Default::default()
                    }
                }
                "del" | "delete" | "rm" | "remove" | "삭제" | "削除" => PromptActionReq {
                    action: "delete".to_string(),
                    id: parts.next().map(String::from),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "reset" | "reset_custom" => PromptActionReq {
                    action: "reset_custom".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                _ => PromptActionReq {
                    action: "hub".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
            };
            backend.on_prompt_action(p_req)?
        }
        "memory" => {
            let trimmed = parsed.args.trim();
            let mut parts = trimmed.split_whitespace();
            let sub = parts.next().unwrap_or("hub").to_ascii_lowercase();
            let rest_after_sub = trimmed
                .split_once(char::is_whitespace)
                .map(|(_, r)| r.trim())
                .unwrap_or("");
            let m_req = match sub.as_str() {
                "list" | "status" | "목록" | "一覧" => MemoryActionReq {
                    action: "list".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "search" | "find" | "검색" | "検索" => MemoryActionReq {
                    action: "search".to_string(),
                    query: if rest_after_sub.is_empty() {
                        None
                    } else {
                        Some(rest_after_sub.to_string())
                    },
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "add" | "upsert" | "save" | "추가" | "追加" => {
                    let (title, content) = rest_after_sub
                        .split_once("::")
                        .map(|(t, c)| (t.trim(), c.trim()))
                        .unwrap_or((rest_after_sub, ""));
                    MemoryActionReq {
                        action: "upsert".to_string(),
                        title: if title.is_empty() {
                            None
                        } else {
                            Some(title.to_string())
                        },
                        content: if content.is_empty() {
                            None
                        } else {
                            Some(content.to_string())
                        },
                        lang: req.lang.clone(),
                        speak: req.speak,
                        ..Default::default()
                    }
                }
                "del" | "delete" | "rm" | "remove" | "삭제" | "削除" => MemoryActionReq {
                    action: "delete".to_string(),
                    title: if rest_after_sub.is_empty() {
                        None
                    } else {
                        Some(rest_after_sub.to_string())
                    },
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "clear" | "초기화" | "消去" => MemoryActionReq {
                    action: "clear".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "interest" | "interests" | "관심사" | "関心" => {
                    let mut ip = rest_after_sub.split_whitespace();
                    let isub = ip.next().unwrap_or("hub").to_ascii_lowercase();
                    let irest = rest_after_sub
                        .split_once(char::is_whitespace)
                        .map(|(_, r)| r.trim())
                        .unwrap_or("");
                    match isub.as_str() {
                        "add" | "추가" | "追加" => MemoryActionReq {
                            action: "add_interest".to_string(),
                            topic: if irest.is_empty() {
                                None
                            } else {
                                Some(irest.to_string())
                            },
                            lang: req.lang.clone(),
                            speak: req.speak,
                            ..Default::default()
                        },
                        "del" | "delete" | "rm" | "remove" | "삭제" | "削除" => MemoryActionReq {
                            action: "remove_interest".to_string(),
                            topic: if irest.is_empty() {
                                None
                            } else {
                                Some(irest.to_string())
                            },
                            lang: req.lang.clone(),
                            speak: req.speak,
                            ..Default::default()
                        },
                        "clear" | "초기화" => MemoryActionReq {
                            action: "clear_interests".to_string(),
                            lang: req.lang.clone(),
                            speak: req.speak,
                            ..Default::default()
                        },
                        _ => MemoryActionReq {
                            action: "hub".to_string(),
                            page: Some(1),
                            lang: req.lang.clone(),
                            speak: req.speak,
                            ..Default::default()
                        },
                    }
                }
                "export" | "md" | "markdown" | "내보내기" => MemoryActionReq {
                    action: "export_markdown".to_string(),
                    lang: req.lang.clone(),
                    speak: false,
                    ..Default::default()
                },
                _ => MemoryActionReq {
                    action: "hub".to_string(),
                    page: Some(0),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
            };
            backend.on_memory_action(m_req)?
        }
        "workspace" => {
            let trimmed = parsed.args.trim();
            let mut parts = trimmed.split_whitespace();
            let sub = parts.next().unwrap_or("hub").to_ascii_lowercase();
            let rest_after_sub = trimmed
                .split_once(char::is_whitespace)
                .map(|(_, r)| r.trim())
                .unwrap_or("");
            let w_req = match sub.as_str() {
                "list" | "status" | "목록" | "一覧" => WorkspaceActionReq {
                    action: "list".to_string(),
                    page: Some(1),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "active" | "current" | "활성" => WorkspaceActionReq {
                    action: "active".to_string(),
                    page: Some(0),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "pin" | "add" | "추가" | "追加" => {
                    let (raw_path, name_opt) = rest_after_sub
                        .split_once(char::is_whitespace)
                        .map(|(p, n)| (p.trim(), Some(n.trim().to_string()).filter(|s| !s.is_empty())))
                        .unwrap_or((rest_after_sub, None));
                    WorkspaceActionReq {
                        action: "pin".to_string(),
                        path: if raw_path.is_empty() {
                            None
                        } else {
                            Some(raw_path.to_string())
                        },
                        name: name_opt,
                        set_active: Some(true),
                        lang: req.lang.clone(),
                        speak: req.speak,
                        ..Default::default()
                    }
                }
                "use" | "select" | "switch" | "전환" | "切替" => WorkspaceActionReq {
                    action: "select".to_string(),
                    id: if rest_after_sub.is_empty() {
                        None
                    } else {
                        Some(rest_after_sub.to_string())
                    },
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "note" | "메모" | "メモ" => WorkspaceActionReq {
                    action: "note".to_string(),
                    note: Some(rest_after_sub.to_string()),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "unpin" | "del" | "delete" | "rm" | "remove" | "해제" | "削除" => {
                    WorkspaceActionReq {
                        action: "unpin".to_string(),
                        id: if rest_after_sub.is_empty() {
                            None
                        } else {
                            Some(rest_after_sub.to_string())
                        },
                        lang: req.lang.clone(),
                        speak: req.speak,
                        ..Default::default()
                    }
                }
                "scan" | "rescan" | "refresh" | "재스캔" => WorkspaceActionReq {
                    action: "scan".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "export" | "md" | "markdown" | "내보내기" => WorkspaceActionReq {
                    action: "export_markdown".to_string(),
                    lang: req.lang.clone(),
                    speak: false,
                    ..Default::default()
                },
                "clear" | "초기화" | "消去" => WorkspaceActionReq {
                    action: "clear".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                _ => WorkspaceActionReq {
                    action: "hub".to_string(),
                    page: Some(0),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
            };
            backend.on_workspace_action(w_req)?
        }
        "inbox" => {
            let trimmed = parsed.args.trim();
            let mut parts = trimmed.split_whitespace();
            let sub = parts.next().unwrap_or("hub").to_ascii_lowercase();
            let rest = trimmed
                .split_once(char::is_whitespace)
                .map(|(_, r)| r.trim())
                .unwrap_or("");
            let i_req = match sub.as_str() {
                "board" | "chalkboard" | "칠판" | "黒板" => InboxActionReq {
                    action: "open_chalkboard".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "digest" | "summary" | "다이제스트" | "요약" | "ダイジェスト" => InboxActionReq {
                    action: "digest".to_string(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "unread" | "pending" | "done" | "error" | "pinned" | "all" | "미확인"
                | "승인대기" | "완료" | "오류" | "핀" => InboxActionReq {
                    action: "hub".to_string(),
                    filter: Some(sub),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "read" | "읽음" | "既読" => {
                    if rest.eq_ignore_ascii_case("all") || rest == "전체" || rest == "全て" {
                        InboxActionReq {
                            action: "mark_all_read".to_string(),
                            lang: req.lang.clone(),
                            speak: req.speak,
                            ..Default::default()
                        }
                    } else {
                        InboxActionReq {
                            action: "mark_read".to_string(),
                            id: rest.parse::<u64>().ok(),
                            read: Some(true),
                            lang: req.lang.clone(),
                            speak: req.speak,
                            ..Default::default()
                        }
                    }
                }
                "pin" | "핀고정" | "ピン" => InboxActionReq {
                    action: "toggle_pin".to_string(),
                    id: rest.parse::<u64>().ok(),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                "clear" | "정리" | "消去" => InboxActionReq {
                    action: if rest.eq_ignore_ascii_case("all") {
                        "clear_all".to_string()
                    } else {
                        "clear_read".to_string()
                    },
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
                _ => InboxActionReq {
                    action: "hub".to_string(),
                    filter: Some("all".to_string()),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                },
            };
            backend.on_inbox_action(i_req)?
        }
        "plan" => {
            let trimmed = parsed.args.trim();
            let mut parts = trimmed.split_whitespace();
            let sub = parts.next().unwrap_or("hub").to_ascii_lowercase();
            let rest = trimmed
                .split_once(char::is_whitespace)
                .map(|(_, r)| r.trim())
                .unwrap_or("");
            let p_req = if let Some(preset) = crate::agent_secretary::SecretaryPreset::parse(&sub) {
                AgentPlanActionReq {
                    action: "stage".to_string(),
                    preset: Some(preset.id().to_string()),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            } else {
                match sub.as_str() {
                    "board" | "chalkboard" | "칠판" | "黒板" => AgentPlanActionReq {
                        action: "open_chalkboard".to_string(),
                        lang: req.lang.clone(),
                        speak: req.speak,
                        ..Default::default()
                    },
                    "toggle" | "skip" | "토글" | "건너뛰기" | "スキップ" => AgentPlanActionReq {
                        action: "toggle_step".to_string(),
                        step_id: rest.parse::<usize>().ok(),
                        lang: req.lang.clone(),
                        speak: req.speak,
                        ..Default::default()
                    },
                    "add" | "추가" | "追加" => AgentPlanActionReq {
                        action: "add_step".to_string(),
                        step_title: Some(rest.to_string()),
                        lang: req.lang.clone(),
                        speak: req.speak,
                        ..Default::default()
                    },
                    "select_all" | "all" | "reset" | "전체" => AgentPlanActionReq {
                        action: "select_all".to_string(),
                        lang: req.lang.clone(),
                        speak: req.speak,
                        ..Default::default()
                    },
                    "run" | "execute" | "go" | "실행" | "実行" => AgentPlanActionReq {
                        action: "run".to_string(),
                        lang: req.lang.clone(),
                        speak: req.speak,
                        ..Default::default()
                    },
                    "cancel" | "clear" | "취소" | "取消" => AgentPlanActionReq {
                        action: "cancel".to_string(),
                        lang: req.lang.clone(),
                        speak: req.speak,
                        ..Default::default()
                    },
                    _ => AgentPlanActionReq {
                        action: "hub".to_string(),
                        lang: req.lang.clone(),
                        speak: req.speak,
                        ..Default::default()
                    },
                }
            };
            backend.on_agent_plan_action(p_req)?
        }
        "budget" => {
            let trimmed = parsed.args.trim();
            let mut parts = trimmed.split_whitespace();
            let sub = parts.next().unwrap_or("hub").to_ascii_lowercase();
            let b_req = if let Some(preset) = crate::agent_budget::BudgetPreset::parse(&sub) {
                SentinelBudgetActionReq {
                    action: "preset".to_string(),
                    preset: Some(preset.id().to_string()),
                    lang: req.lang.clone(),
                    speak: req.speak,
                    ..Default::default()
                }
            } else {
                match sub.as_str() {
                    "board" | "chalkboard" | "칠판" | "黒板" => SentinelBudgetActionReq {
                        action: "open_chalkboard".to_string(),
                        lang: req.lang.clone(),
                        speak: req.speak,
                        ..Default::default()
                    },
                    "revoke" | "off" | "stop" | "clear" | "철회" | "해제" | "撤回" => {
                        SentinelBudgetActionReq {
                            action: "revoke".to_string(),
                            reason: Some("Slash /budget revoke".to_string()),
                            lang: req.lang.clone(),
                            speak: req.speak,
                            ..Default::default()
                        }
                    }
                    "grant" | "부여" | "허용" | "許可" => {
                        let mins = parts
                            .next()
                            .and_then(|t| t.trim_end_matches('m').parse::<u32>().ok())
                            .unwrap_or(15);
                        let ops = parts
                            .next()
                            .and_then(|t| t.parse::<u32>().ok())
                            .unwrap_or(5);
                        let max_risk = parts.next().unwrap_or("low").to_string();
                        SentinelBudgetActionReq {
                            action: "grant".to_string(),
                            max_risk: Some(max_risk),
                            duration_mins: Some(mins),
                            max_ops: Some(ops),
                            lang: req.lang.clone(),
                            speak: req.speak,
                            ..Default::default()
                        }
                    }
                    _ => SentinelBudgetActionReq {
                        action: "hub".to_string(),
                        lang: req.lang.clone(),
                        speak: req.speak,
                        ..Default::default()
                    },
                }
            };
            backend.on_sentinel_budget_action(b_req)?
        }
        _ => unreachable!(),
    };
    Ok(json!({
        "command": parsed.command,
        "args": parsed.args,
        "result": result,
    }))
}

pub fn execute_bond_action_with_dir(
    config_dir: &std::path::Path,
    default_shell: &str,
    default_lang: crate::i18n::UiLang,
    req: BondActionReq,
    persist: bool,
) -> Result<Value, String> {
    let shell = req
        .shell_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_shell);
    let lang = match req.lang.as_deref().map(str::trim) {
        Some("ja") => crate::i18n::UiLang::Ja,
        Some("ko") => crate::i18n::UiLang::Ko,
        Some("en") => crate::i18n::UiLang::En,
        _ => default_lang,
    };
    let act = req.action.trim().to_ascii_lowercase();
    match act.as_str() {
        "" | "status" => {
            let sum = crate::bond_games::get_shell_bond_summary(config_dir, shell, lang);
            Ok(crate::bond_games::bond_summary_json(&sum))
        }
        "pet" => {
            let (sum, gain, leveled_up) = crate::bond_games::record_bond_event(
                config_dir,
                shell,
                crate::bond_games::BondEventKind::Pet,
                lang,
                persist,
            );
            let mut val = crate::bond_games::bond_summary_json(&sum);
            if let Some(m) = val.as_object_mut() {
                m.insert("gained_xp".to_string(), json!(gain));
                m.insert("leveled_up".to_string(), json!(leveled_up));
            }
            Ok(val)
        }
        "treat" => {
            let (sum, gain, leveled_up) = crate::bond_games::record_bond_event(
                config_dir,
                shell,
                crate::bond_games::BondEventKind::Treat,
                lang,
                persist,
            );
            let script =
                crate::bond_games::build_treat_reaction_script(&sum, gain, leveled_up, lang);
            let mut val = crate::bond_games::bond_summary_json(&sum);
            if let Some(m) = val.as_object_mut() {
                m.insert("gained_xp".to_string(), json!(gain));
                m.insert("leveled_up".to_string(), json!(leveled_up));
                m.insert("sakura_script".to_string(), json!(script));
            }
            Ok(val)
        }
        "rps" => {
            let raw_move = req.choice.as_deref().unwrap_or("");
            let Some(user_move) = crate::bond_games::RpsMove::parse(raw_move) else {
                return Err(format!(
                    "Invalid RPS choice '{raw_move}' (expected rock|paper|scissors)"
                ));
            };
            let (bot_move, outcome, sum, gain, script) = crate::bond_games::play_rps_round(
                config_dir,
                shell,
                user_move,
                None,
                lang,
                persist,
            );
            let mut val = crate::bond_games::bond_summary_json(&sum);
            if let Some(m) = val.as_object_mut() {
                m.insert("user_move".to_string(), json!(user_move.id()));
                m.insert("bot_move".to_string(), json!(bot_move.id()));
                m.insert("outcome".to_string(), json!(outcome));
                m.insert("gained_xp".to_string(), json!(gain));
                m.insert("sakura_script".to_string(), json!(script));
            }
            Ok(val)
        }
        "quiz_next" => {
            let q = crate::bond_games::pick_quiz_question(req.quiz_id);
            let (prompt, choices) = match lang {
                crate::i18n::UiLang::Ja => (q.prompt_ja, q.choices_ja),
                crate::i18n::UiLang::Ko => (q.prompt_ko, q.choices_ko),
                crate::i18n::UiLang::En => (q.prompt_en, q.choices_en),
            };
            Ok(json!({
                "quiz_id": q.id,
                "prompt": prompt,
                "choices": choices,
                "sakura_script": crate::bond_games::build_quiz_question_script(q, lang),
            }))
        }
        "quiz_answer" => {
            let Some(qid) = req.quiz_id else {
                return Err("quiz_id is required for quiz_answer".to_string());
            };
            let Some(cidx) = req.choice_idx else {
                return Err("choice_idx is required for quiz_answer".to_string());
            };
            let (correct, sum, gain, script) = crate::bond_games::answer_quiz_question(
                config_dir, shell, qid, cidx, lang, persist,
            )?;
            let mut val = crate::bond_games::bond_summary_json(&sum);
            if let Some(m) = val.as_object_mut() {
                m.insert("quiz_id".to_string(), json!(qid));
                m.insert("correct".to_string(), json!(correct));
                m.insert("gained_xp".to_string(), json!(gain));
                m.insert("sakura_script".to_string(), json!(script));
            }
            Ok(val)
        }
        "reset" => {
            let sum = if persist {
                crate::bond_games::reset_shell_bond(config_dir, shell, lang)
            } else {
                crate::bond_games::summarize_bond(
                    shell,
                    &crate::bond_games::ShellBondRecord::default(),
                    lang,
                )
            };
            Ok(crate::bond_games::bond_summary_json(&sum))
        }
        other => Err(format!(
            "Invalid bond action '{other}' (expected status|pet|treat|rps|quiz_next|quiz_answer|reset)"
        )),
    }
}

#[derive(Clone)]
struct AppState {
    backend: Arc<dyn ServerBackend>,
    http_port: u16,
    tcp_port: u16,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct BondActionReq {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub choice: Option<String>,
    #[serde(default)]
    pub quiz_id: Option<usize>,
    #[serde(default)]
    pub choice_idx: Option<usize>,
    #[serde(default)]
    pub shell_id: Option<String>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub speak: bool,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct SlashCommandReq {
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub speak: bool,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct WellnessActionReq {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub interval_min: Option<u32>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub speak: bool,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct AgentActionReq {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub steps: Vec<String>,
    #[serde(default)]
    pub step_id: Option<usize>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub action_key: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub permission: Option<String>,
    #[serde(default)]
    pub preview_lines: Vec<String>,
    #[serde(default)]
    pub reversible: Option<bool>,
    #[serde(default)]
    pub target_scope: Option<String>,
    #[serde(default)]
    pub clipboard_text: Option<String>,
    #[serde(default)]
    pub allow_always: bool,
    #[serde(default)]
    pub history_index: Option<usize>,
    #[serde(default)]
    pub delta: Option<isize>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub speak: bool,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct OrganizeActionReq {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub plan_id: Option<String>,
    #[serde(default)]
    pub batch_id: Option<String>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub speak: bool,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct McpHubActionReq {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub server_id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub allowed_tools: Option<Vec<String>>,
    #[serde(default)]
    pub allow_write_tools: Option<bool>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub tool_name: Option<String>,
    #[serde(default)]
    pub arguments: Option<Value>,
    #[serde(default)]
    pub force_approval: bool,
    #[serde(default)]
    pub call_id: Option<String>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub speak: bool,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct ModelAdvisorActionReq {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub ram_gb: Option<f64>,
    #[serde(default)]
    pub cpu_cores: Option<usize>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub speak: bool,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct AgentSecurityActionReq {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub action_key: Option<String>,
    #[serde(default)]
    pub decision: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub speak: bool,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct PromptActionReq {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub input: Option<String>,
    #[serde(default)]
    pub clipboard: Option<String>,
    #[serde(default)]
    pub arguments: Option<std::collections::BTreeMap<String, String>>,
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub speak: bool,
    #[serde(default)]
    pub copy_only: bool,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct MemoryActionReq {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub shell_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub topic: Option<String>,
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub speak: bool,
}

#[derive(Deserialize, Default, Clone, Debug)]
struct MemoryQuery {
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    shell_id: Option<String>,
}

#[derive(Deserialize, Default, Clone, Debug)]
struct InboxQuery {
    #[serde(default)]
    filter: Option<String>,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct SentinelBudgetActionReq {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default)]
    pub max_risk: Option<String>,
    #[serde(default)]
    pub duration_mins: Option<u32>,
    #[serde(default)]
    pub max_ops: Option<u32>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub action_key: Option<String>,
    #[serde(default)]
    pub permission: Option<String>,
    #[serde(default)]
    pub risk_level: Option<String>,
    #[serde(default)]
    pub target_scope: Option<String>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub speak: bool,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct AgentPlanActionReq {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub steps: Option<Vec<String>>,
    #[serde(default)]
    pub step_id: Option<usize>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub enabled_step_ids: Option<Vec<usize>>,
    #[serde(default)]
    pub step_title: Option<String>,
    #[serde(default)]
    pub permission: Option<String>,
    #[serde(default)]
    pub clipboard_text: Option<String>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub speak: bool,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct InboxActionReq {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub filter: Option<String>,
    #[serde(default)]
    pub id: Option<u64>,
    #[serde(default)]
    pub read: Option<bool>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub severity: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub action_hint: Option<String>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub speak: bool,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct WorkspaceActionReq {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub set_active: Option<bool>,
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub speak: bool,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct RoutineActionReq {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default)]
    pub cadence: Option<String>,
    #[serde(default)]
    pub time: Option<String>,
    #[serde(default)]
    pub hour: Option<u8>,
    #[serde(default)]
    pub minute: Option<u8>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub clipboard_text: Option<String>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub speak: bool,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct AmbientActionReq {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default)]
    pub volume: Option<f32>,
    #[serde(default)]
    pub sync_pomodoro: Option<bool>,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct BacklogQuery {
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub pinned_only: Option<bool>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct BacklogActionReq {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub index: Option<usize>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub pinned_only: Option<bool>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct NarrateReq {
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default)]
    pub episode: Option<String>,
    #[serde(default)]
    pub start_index: Option<usize>,
    #[serde(default)]
    pub resume: bool,
    #[serde(default)]
    pub source_key: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct KindleNarrateReq {
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub direction: Option<String>,
    #[serde(default)]
    pub max_pages: Option<usize>,
    #[serde(default)]
    pub page_turn_delay_ms: Option<u64>,
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default)]
    pub tts_engine: Option<String>,
    #[serde(default)]
    pub speaker_id: Option<i64>,
    #[serde(default)]
    pub open_browser: Option<bool>,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct DiaryActionReq {
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub tasks: Option<Vec<String>>,
    #[serde(default)]
    pub task_index: Option<usize>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub history_index: Option<usize>,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct KnowledgeActionReq {
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub top_k: Option<usize>,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct FocusActionReq {
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub minutes: Option<u32>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub preset_idx: Option<usize>,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct CaptureReq {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Deserialize, Default, Clone, Debug)]
pub struct BriefingActionReq {
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub lang: Option<String>,
}

#[derive(Deserialize)]
struct SpeakReq {
    script: Option<String>,
}

#[derive(Deserialize)]
struct ChatReq {
    message: Option<String>,
}

#[derive(Deserialize)]
struct EventReq {
    event: Option<String>,
    detail: Option<String>,
}

#[derive(Deserialize)]
struct SkinReq {
    shell: Option<String>,
    balloon: Option<String>,
}

#[derive(Deserialize)]
struct ProviderReq {
    provider: Option<String>,
    model: Option<String>,
}

/// JSON payload for configuring TTS engine, speaker overrides, archetype, or AivisHub model install.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct VoiceConfigReq {
    pub voice_tts: Option<bool>,
    pub tts_engine: Option<String>,
    pub sakura_speaker_id: Option<i64>,
    #[serde(default)]
    pub clear_sakura_speaker: bool,
    pub kero_speaker_id: Option<i64>,
    #[serde(default)]
    pub clear_kero_speaker: bool,
    pub kero_voice_archetype: Option<String>,
    pub install_aivm_uuid: Option<String>,
    pub uninstall_aivm_uuid: Option<String>,
    pub voice_speed: Option<f32>,
    pub voice_intonation: Option<f32>,
    #[serde(default)]
    pub kindle_tts_engine: Option<String>,
    #[serde(default)]
    pub kindle_voice_speaker: Option<i64>,
    #[serde(default)]
    pub clear_kindle_voice_speaker: bool,
}

/// JSON payload for quick sticky memo actions (`add` / `toggle` / `delete` / `clear_done`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct MemoActionReq {
    pub action: Option<String>,
    pub text: Option<String>,
    pub id: Option<u64>,
}

/// JSON payload for calendar sync configuration & actions (Google / OS / Apple iCloud / Yahoo! Japan / Yahoo / iCal).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct CalendarConfigReq {
    pub action: Option<String>,
    pub enabled: Option<bool>,
    pub use_os_native: Option<bool>,
    pub add_ics_url: Option<String>,
    #[serde(default)]
    pub clear_ics_urls: bool,
    pub home_location: Option<String>,
    pub default_travel_mins: Option<u32>,
    pub prep_mins: Option<u32>,
    pub remind_mins: Option<u32>,
    pub briefing_interval_mins: Option<u32>,
}

/// JSON payload for reading/updating skin opacity, scale, and OS convenience settings.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SettingsPatchReq {
    pub skin_opacity: Option<f32>,
    pub balloon_opacity: Option<f32>,
    pub character_scale: Option<f32>,
    pub opaque_on_hover: Option<bool>,
    pub eye_tracking: Option<bool>,
    pub lock_position: Option<bool>,
    pub snap_to_bottom: Option<bool>,
    pub click_through_mode: Option<bool>,
    pub show_kero: Option<bool>,
    pub always_on_top: Option<bool>,
    pub live2d_motion: Option<bool>,
    pub hourly_chime: Option<bool>,
    pub morning_briefing_enabled: Option<bool>,
    pub morning_briefing_hour: Option<u8>,
    pub ambient_sound_preset: Option<String>,
    pub ambient_sound_volume: Option<f32>,
    pub ambient_sync_pomodoro: Option<bool>,
    pub auto_talk_interval_sec: Option<u64>,
    pub interest_news_weight: Option<f32>,
    pub interests: Option<Vec<String>>,
    #[serde(default)]
    pub clear_interests: bool,
    pub ui_language: Option<String>,
    pub quiet_mode: Option<bool>,
    pub auto_hide_on_fullscreen: Option<bool>,
    pub characters_hidden: Option<bool>,
    pub auto_start_at_login: Option<bool>,
    pub power_save_mode: Option<String>,
    pub low_battery_alert: Option<bool>,
    pub pomodoro_preset_idx: Option<usize>,
    pub pomodoro_action: Option<String>,
    pub voice_speed: Option<f32>,
    pub voice_intonation: Option<f32>,
    pub macos_accept_first_mouse: Option<bool>,
    pub macos_window_shadow: Option<bool>,
    pub macos_show_in_dock: Option<bool>,
    pub windows_skip_taskbar: Option<bool>,
    pub windows_undecorated_shadow: Option<bool>,
    pub linux_prefer_x11: Option<bool>,
    pub linux_respect_workarea: Option<bool>,
    pub router_model: Option<String>,
    pub coding_model: Option<String>,
    pub reasoning_model: Option<String>,
    pub cloud_fallback: Option<String>,
    #[serde(default)]
    pub reset_defaults: bool,
    #[serde(default)]
    pub reset_tab: Option<String>,
}

pub fn validate_settings_patch(req: &SettingsPatchReq) -> Result<(), String> {
    if let Some(v) = req.skin_opacity {
        if !v.is_finite() || !(0.15..=1.0).contains(&v) {
            return Err("Invalid skin_opacity: must be finite and within 0.15..=1.0".to_string());
        }
    }
    if let Some(v) = req.balloon_opacity {
        if !v.is_finite() || !(0.25..=1.0).contains(&v) {
            return Err("Invalid balloon_opacity: must be finite and within 0.25..=1.0".to_string());
        }
    }
    if let Some(v) = req.character_scale {
        if !v.is_finite() || !(0.50..=1.50).contains(&v) {
            return Err("Invalid character_scale: must be finite and within 0.50..=1.50".to_string());
        }
    }
    if let Some(v) = req.auto_talk_interval_sec {
        if v != 0 && !(30..=1800).contains(&v) {
            return Err(
                "Invalid auto_talk_interval_sec: must be 0 (OFF) or within 30..=1800".to_string(),
            );
        }
    }
    if let Some(v) = req.interest_news_weight {
        if !v.is_finite() || !(0.0..=0.80).contains(&v) {
            return Err(
                "Invalid interest_news_weight: must be finite and within 0.0..=0.80".to_string(),
            );
        }
    }
    if let Some(ref tab_raw) = req.reset_tab {
        if crate::config_store::parse_settings_tab_id(tab_raw).is_none() {
            return Err(format!(
                "Invalid reset_tab '{tab_raw}': expected appearance|os|voice|ai (or 0..3)"
            ));
        }
    }
    if let Some(ref lang) = req.ui_language {
        if !crate::i18n::is_valid_ui_language_setting(lang) {
            return Err("Invalid ui_language: must be one of auto, ja, ko, en".to_string());
        }
    }
    if let Some(ref ps) = req.power_save_mode {
        if !crate::accessory_utils::is_valid_power_save_mode(ps) {
            return Err("Invalid power_save_mode: must be one of auto, on, off".to_string());
        }
    }
    for (field, val_opt) in [
        ("router_model", &req.router_model),
        ("coding_model", &req.coding_model),
        ("reasoning_model", &req.reasoning_model),
    ] {
        if let Some(raw) = val_opt {
            let trimmed = raw.trim();
            if trimmed.chars().count() > 96 || trimmed.chars().any(|c| c.is_control()) {
                return Err(format!(
                    "Invalid {field}: must be <= 96 chars without control characters"
                ));
            }
            if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("auto") {
                crate::agent_engine::assert_allowed_model(trimmed)?;
            }
        }
    }
    if let Some(ref cf) = req.cloud_fallback {
        if !crate::agent_engine::is_valid_cloud_fallback_provider(cf) {
            return Err(
                "Invalid cloud_fallback: must be empty/off or one of gemini-paid, gemini-api, claude, chatgpt-free, openai-compatible"
                    .to_string(),
            );
        }
    }
    if let Some(idx) = req.pomodoro_preset_idx {
        if idx >= crate::accessory_utils::POMODORO_PRESETS.len() {
            return Err(format!(
                "Invalid pomodoro_preset_idx: must be 0..{}",
                crate::accessory_utils::POMODORO_PRESETS.len() - 1
            ));
        }
    }
    if let Some(ref act) = req.pomodoro_action {
        let low = act.trim().to_ascii_lowercase();
        if !matches!(low.as_str(), "start" | "pause" | "toggle" | "stop" | "skip") {
            return Err(
                "Invalid pomodoro_action: must be one of start, pause, toggle, stop, skip"
                    .to_string(),
            );
        }
    }
    if let Some(v) = req.voice_speed {
        if !v.is_finite() || !(0.75..=1.35).contains(&v) {
            return Err("Invalid voice_speed: must be finite and within 0.75..=1.35".to_string());
        }
    }
    if let Some(v) = req.voice_intonation {
        if !v.is_finite() || !(0.70..=1.50).contains(&v) {
            return Err(
                "Invalid voice_intonation: must be finite and within 0.70..=1.50".to_string(),
            );
        }
    }
    if let Some(h) = req.morning_briefing_hour {
        if !(crate::morning_briefing::MIN_BRIEFING_HOUR
            ..=crate::morning_briefing::MAX_BRIEFING_HOUR)
            .contains(&h)
        {
            return Err(format!(
                "Invalid morning_briefing_hour: must be within {}..={}",
                crate::morning_briefing::MIN_BRIEFING_HOUR,
                crate::morning_briefing::MAX_BRIEFING_HOUR
            ));
        }
    }
    if let Some(ref p) = req.ambient_sound_preset {
        if !crate::ambient_sound::is_valid_ambient_preset(p) {
            return Err(format!(
                "Invalid ambient_sound_preset '{p}': expected rain|fireplace|brown_noise|lofi_drone"
            ));
        }
    }
    if let Some(v) = req.ambient_sound_volume {
        if !v.is_finite()
            || !(crate::ambient_sound::MIN_AMBIENT_VOLUME
                ..=crate::ambient_sound::MAX_AMBIENT_VOLUME)
                .contains(&v)
        {
            return Err(format!(
                "Invalid ambient_sound_volume: must be finite and within {}..={}",
                crate::ambient_sound::MIN_AMBIENT_VOLUME,
                crate::ambient_sound::MAX_AMBIENT_VOLUME
            ));
        }
    }
    Ok(())
}

async fn handle_health(State(st): State<AppState>) -> Json<Value> {
    let mut obj = st.backend.get_health();
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
        map.insert("httpPort".to_string(), json!(st.http_port));
        map.insert("sstpTcpPort".to_string(), json!(st.tcp_port));
        map.insert(
            "mcpEndpoint".to_string(),
            json!(format!("http://127.0.0.1:{}/mcp", st.http_port)),
        );
    }
    Json(obj)
}

async fn handle_skins(State(st): State<AppState>) -> Json<Value> {
    let mut obj = st.backend.get_skins();
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_providers(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_providers())
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_speak(State(st): State<AppState>, Json(req): Json<SpeakReq>) -> Response {
    let script = req.script.unwrap_or_default();
    if script.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": "script required"})),
        )
            .into_response();
    }
    let acts = st.backend.on_speak(&script);
    (StatusCode::OK, Json(json!({"ok": true, "actions": acts}))).into_response()
}

async fn handle_chat(State(st): State<AppState>, Json(req): Json<ChatReq>) -> Response {
    let msg = req.message.unwrap_or_default().trim().to_string();
    if msg.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": "message required"})),
        )
            .into_response();
    }
    let b = st.backend.clone();
    match tokio::task::spawn_blocking(move || b.on_chat(&msg)).await {
        Ok(rep) => {
            let mut val = serde_json::to_value(rep).unwrap_or_else(|_| json!({}));
            if let Some(m) = val.as_object_mut() {
                m.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(val)).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"ok": false, "error": e.to_string()})),
        )
            .into_response(),
    }
}

async fn handle_event(State(st): State<AppState>, Json(req): Json<EventReq>) -> Response {
    let ev = req
        .event
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "ExternalEvent".to_string());
    let detail = req.detail.unwrap_or_default();
    let b = st.backend.clone();
    match tokio::task::spawn_blocking(move || b.on_event(&ev, &detail)).await {
        Ok(rep) => {
            let mut val = serde_json::to_value(rep).unwrap_or_else(|_| json!({}));
            if let Some(m) = val.as_object_mut() {
                m.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(val)).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"ok": false, "error": e.to_string()})),
        )
            .into_response(),
    }
}

async fn handle_switch_skin(State(st): State<AppState>, Json(req): Json<SkinReq>) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_switch_skin(req.shell, req.balloon)).await;
    match res {
        Ok(Ok(mut val)) => {
            if let Some(m) = val.as_object_mut() {
                m.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(val)).into_response()
        }
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"ok": false, "error": e})),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"ok": false, "error": e.to_string()})),
        )
            .into_response(),
    }
}

async fn handle_switch_provider(
    State(st): State<AppState>,
    Json(req): Json<ProviderReq>,
) -> Response {
    let provider = req.provider.unwrap_or_default().trim().to_string();
    if provider.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": "provider required"})),
        )
            .into_response();
    }
    let b = st.backend.clone();
    let res =
        tokio::task::spawn_blocking(move || b.on_switch_provider(provider, req.model)).await;
    match res {
        Ok(Ok(mut val)) => {
            if let Some(m) = val.as_object_mut() {
                m.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(val)).into_response()
        }
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"ok": false, "error": e})),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"ok": false, "error": e.to_string()})),
        )
            .into_response(),
    }
}

async fn handle_get_voices(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_voices())
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

/// Validate `/api/voice` request fields before invoking TTS engine discovery or model install/uninstall.
pub fn validate_voice_config_req(req: &VoiceConfigReq) -> Result<(), String> {
    if let Some(ref eng) = req.tts_engine {
        let low = eng.trim().to_ascii_lowercase();
        if !matches!(
            low.as_str(),
            "auto"
                | "aivisspeech"
                | "aivis"
                | "voicevox"
                | "vv"
                | "coeiroink"
                | "edge-tts"
                | "edge"
                | "edgetts"
                | "os"
                | "native"
        ) {
            return Err(format!(
                "Invalid tts_engine: '{eng}' (allowed: auto, aivisspeech, voicevox, coeiroink, edge-tts, os)"
            ));
        }
    }
    if let Some(ref keng) = req.kindle_tts_engine {
        let low = keng.trim().to_ascii_lowercase();
        if !matches!(
            low.as_str(),
            "" | "inherit"
                | "default"
                | "auto"
                | "aivisspeech"
                | "aivis"
                | "voicevox"
                | "vv"
                | "coeiroink"
                | "edge-tts"
                | "edge"
                | "edgetts"
                | "os"
                | "native"
        ) {
            return Err(format!(
                "Invalid kindle_tts_engine: '{keng}' (allowed: inherit, auto, aivisspeech, voicevox, coeiroink, edge-tts, os)"
            ));
        }
    }
    if let Some(ref arch) = req.kero_voice_archetype {
        let low = arch.trim().to_ascii_lowercase();
        if !low.is_empty()
            && !matches!(
                low.as_str(),
                "auto" | "default" | "boy" | "boyish" | "girl" | "female" | "female_partner" | "male" | "youth_male" | "man"
            )
        {
            return Err(format!("Invalid kero_voice_archetype: '{arch}'"));
        }
    }
    if let Some(ref uuid) = req.install_aivm_uuid {
        let trimmed = uuid.trim();
        if !trimmed.is_empty() && !crate::companion_extras::is_valid_aivm_uuid(trimmed) {
            return Err(format!("Invalid install_aivm_uuid: '{uuid}'"));
        }
    }
    if let Some(ref uuid) = req.uninstall_aivm_uuid {
        let trimmed = uuid.trim();
        if !trimmed.is_empty() && !crate::companion_extras::is_valid_aivm_uuid(trimmed) {
            return Err(format!("Invalid uninstall_aivm_uuid: '{uuid}'"));
        }
    }
    if let Some(v) = req.voice_speed {
        if !v.is_finite() || !(0.75..=1.35).contains(&v) {
            return Err("Invalid voice_speed: must be finite and within 0.75..=1.35".to_string());
        }
    }
    if let Some(v) = req.voice_intonation {
        if !v.is_finite() || !(0.70..=1.50).contains(&v) {
            return Err(
                "Invalid voice_intonation: must be finite and within 0.70..=1.50".to_string(),
            );
        }
    }
    Ok(())
}

async fn handle_post_voice(
    State(st): State<AppState>,
    Json(req): Json<VoiceConfigReq>,
) -> Response {
    if let Err(err) = validate_voice_config_req(&req) {
        return (StatusCode::BAD_REQUEST, Json(json!({"ok": false, "error": err}))).into_response();
    }
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_configure_voice(req)).await;
    match res {
        Ok(Ok(mut val)) => {
            if let Some(m) = val.as_object_mut() {
                m.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(val)).into_response()
        }
        Ok(Err(e)) => {
            let status = if e.contains("Invalid") || e.contains("不正") {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            };
            (status, Json(json!({"ok": false, "error": e}))).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"ok": false, "error": e.to_string()})),
        )
            .into_response(),
    }
}

async fn handle_get_settings(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_settings())
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

pub fn filter_backlog_snapshot(
    mut obj: Value,
    query: Option<&str>,
    pinned_only: bool,
    limit: Option<usize>,
) -> Value {
    let q_trimmed = query.map(str::trim).unwrap_or("");
    let tokens: Vec<String> = q_trimmed
        .split_whitespace()
        .map(|t| t.to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    let max_items = limit.map(|l| l.clamp(1, 60));

    let item_matches = |v: &Value| -> bool {
        if tokens.is_empty() {
            return true;
        }
        let sak = v.get("sakura_text").and_then(Value::as_str).unwrap_or("");
        let ker = v.get("kero_text").and_then(Value::as_str).unwrap_or("");
        let mut hay = String::with_capacity(sak.len() + ker.len() + 16);
        hay.push_str(&sak.to_lowercase());
        hay.push('\n');
        hay.push_str(&ker.to_lowercase());
        if let Some(urls) = v.get("urls").and_then(Value::as_array) {
            for pair in urls {
                if let Some(arr) = pair.as_array() {
                    for s in arr.iter().filter_map(Value::as_str) {
                        hay.push(' ');
                        hay.push_str(&s.to_lowercase());
                    }
                }
            }
        }
        tokens.iter().all(|tok| hay.contains(tok.as_str()))
    };

    if let Some(map) = obj.as_object_mut() {
        let mut pinned_arr: Vec<Value> = map
            .get("pinned")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut entries_arr: Vec<Value> = map
            .get("entries")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        if !tokens.is_empty() {
            pinned_arr.retain(&item_matches);
            entries_arr.retain(&item_matches);
        }
        if pinned_only {
            entries_arr.clear();
        }
        if let Some(lim) = max_items {
            if pinned_arr.len() > lim {
                pinned_arr.truncate(lim);
            }
            if entries_arr.len() > lim {
                entries_arr.truncate(lim);
            }
        }
        let mut matches: Vec<Value> = Vec::new();
        for p in &pinned_arr {
            let mut item = p.clone();
            if let Some(m) = item.as_object_mut() {
                m.insert("pinned".to_string(), json!(true));
            }
            matches.push(item);
        }
        if !pinned_only {
            for e in &entries_arr {
                let mut item = e.clone();
                if let Some(m) = item.as_object_mut() {
                    m.insert("pinned".to_string(), json!(false));
                }
                matches.push(item);
            }
        }
        if let Some(lim) = max_items {
            if matches.len() > lim {
                matches.truncate(lim);
            }
        }
        map.insert("count".to_string(), json!(entries_arr.len()));
        map.insert("entries".to_string(), Value::Array(entries_arr));
        map.insert("pinned_count".to_string(), json!(pinned_arr.len()));
        map.insert("pinned".to_string(), Value::Array(pinned_arr));
        if !q_trimmed.is_empty() || pinned_only {
            map.insert("query".to_string(), json!(q_trimmed));
            map.insert("pinned_only".to_string(), json!(pinned_only));
            map.insert("match_count".to_string(), json!(matches.len()));
            map.insert("matches".to_string(), Value::Array(matches));
        }
    }
    obj
}

async fn handle_get_backlog(
    State(st): State<AppState>,
    Query(q): Query<BacklogQuery>,
) -> Json<Value> {
    let b = st.backend.clone();
    let raw = tokio::task::spawn_blocking(move || b.get_backlog())
        .await
        .unwrap_or_else(|_| json!({ "count": 0, "entries": [], "pinned_count": 0, "pinned": [] }));
    let mut obj = filter_backlog_snapshot(
        raw,
        q.q.as_deref(),
        q.pinned_only.unwrap_or(false),
        q.limit,
    );
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_backlog(
    State(st): State<AppState>,
    Json(req): Json<BacklogActionReq>,
) -> Response {
    let act = req.action.trim().to_ascii_lowercase();
    if !matches!(
        act.as_str(),
        "list" | "search" | "pin_latest" | "pin" | "unpin" | "clear_pins"
    ) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "ok": false,
                "error": "invalid backlog action (expected list|search|pin_latest|pin|unpin|clear_pins)"
            })),
        )
            .into_response();
    }
    if act == "unpin" && req.id.as_deref().map(str::trim).unwrap_or("").is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "id is required for unpin" })),
        )
            .into_response();
    }
    let b = st.backend.clone();
    if act == "list" || act == "search" {
        let query = req.query.clone();
        let pinned_only = req.pinned_only.unwrap_or(false);
        let limit = req.limit;
        let raw = tokio::task::spawn_blocking(move || b.get_backlog())
            .await
            .unwrap_or_else(|_| json!({ "count": 0, "entries": [], "pinned_count": 0, "pinned": [] }));
        let mut obj = filter_backlog_snapshot(raw, query.as_deref(), pinned_only, limit);
        if let Some(map) = obj.as_object_mut() {
            map.insert("ok".to_string(), json!(true));
        }
        return (StatusCode::OK, Json(obj)).into_response();
    }
    match tokio::task::spawn_blocking(move || b.on_backlog_action(req)).await {
        Ok(Ok(mut val)) => {
            if let Some(map) = val.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(val)).into_response()
        }
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": format!("backlog task failed: {e}") })),
        )
            .into_response(),
    }
}

async fn handle_get_memos(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_memos())
        .await
        .unwrap_or_else(|_| json!({ "count": 0, "memos": [] }));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_memos(
    State(st): State<AppState>,
    Json(req): Json<MemoActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_memo_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_calendar(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_calendar())
        .await
        .unwrap_or_else(|_| json!({ "enabled": false, "count": 0, "events": [] }));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_get_narrate(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_narration())
        .await
        .unwrap_or_else(|_| json!({ "active": false }));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_narrate(
    State(st): State<AppState>,
    Json(req): Json<NarrateReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_narrate_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_post_narrate_kindle(
    State(st): State<AppState>,
    Json(req): Json<KindleNarrateReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_kindle_narrate_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_diary(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_diary())
        .await
        .unwrap_or_else(|_| json!({ "tasks": [] }));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_get_knowledge(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_knowledge())
        .await
        .unwrap_or_else(|_| json!({ "folder_count": 0, "folders": [], "file_count": 0, "chunk_count": 0 }));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_knowledge(
    State(st): State<AppState>,
    Json(req): Json<KnowledgeActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_knowledge_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_focus(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_focus())
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_focus(
    State(st): State<AppState>,
    Json(req): Json<FocusActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_focus_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_post_capture(
    State(st): State<AppState>,
    Json(req): Json<CaptureReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_capture_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_briefing(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_briefing())
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_briefing(
    State(st): State<AppState>,
    Json(req): Json<BriefingActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_briefing_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_ambient(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_ambient())
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_ambient(
    State(st): State<AppState>,
    Json(req): Json<AmbientActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_ambient_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_bond(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_bond())
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_bond(
    State(st): State<AppState>,
    Json(req): Json<BondActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_bond_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_commands(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_commands())
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_commands(
    State(st): State<AppState>,
    Json(req): Json<SlashCommandReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_slash_command(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_wellness(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_wellness())
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_wellness(
    State(st): State<AppState>,
    Json(req): Json<WellnessActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_wellness_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_agent(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_agent())
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_agent(
    State(st): State<AppState>,
    Json(req): Json<AgentActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_agent_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_routines(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_routines())
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_routines(
    State(st): State<AppState>,
    Json(req): Json<RoutineActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_routine_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_organize(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_organizer())
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_organize(
    State(st): State<AppState>,
    Json(req): Json<OrganizeActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_organizer_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_mcp_hub(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_mcp_hub())
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_mcp_hub(
    State(st): State<AppState>,
    Json(req): Json<McpHubActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_mcp_hub_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_model_advisor(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_model_advisor())
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_model_advisor(
    State(st): State<AppState>,
    Json(req): Json<ModelAdvisorActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_model_advisor_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_agent_security(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_agent_security())
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_agent_security(
    State(st): State<AppState>,
    Json(req): Json<AgentSecurityActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_agent_security_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_prompts(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_prompts())
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_prompts(
    State(st): State<AppState>,
    Json(req): Json<PromptActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_prompt_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_memory(
    State(st): State<AppState>,
    Query(q): Query<MemoryQuery>,
) -> Json<Value> {
    let b = st.backend.clone();
    let has_filter = q
        .q
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
        || q.shell_id
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
    let mut obj = tokio::task::spawn_blocking(move || {
        if has_filter {
            b.on_memory_action(MemoryActionReq {
                action: "search".to_string(),
                shell_id: q.shell_id,
                query: q.q,
                ..Default::default()
            })
            .unwrap_or_else(|_| b.get_memory())
        } else {
            b.get_memory()
        }
    })
    .await
    .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_memory(
    State(st): State<AppState>,
    Json(req): Json<MemoryActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_memory_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_workspace(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_workspace())
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_workspace(
    State(st): State<AppState>,
    Json(req): Json<WorkspaceActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_workspace_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_sentinel_budget(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_sentinel_budget())
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_sentinel_budget(
    State(st): State<AppState>,
    Json(req): Json<SentinelBudgetActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_sentinel_budget_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_agent_plan(State(st): State<AppState>) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_agent_plan())
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_agent_plan(
    State(st): State<AppState>,
    Json(req): Json<AgentPlanActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_agent_plan_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_get_inbox(
    State(st): State<AppState>,
    Query(q): Query<InboxQuery>,
) -> Json<Value> {
    let b = st.backend.clone();
    let mut obj = tokio::task::spawn_blocking(move || b.get_inbox(q.filter.as_deref()))
        .await
        .unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
    }
    Json(obj)
}

async fn handle_post_inbox(
    State(st): State<AppState>,
    Json(req): Json<InboxActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_inbox_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_post_diary(
    State(st): State<AppState>,
    Json(req): Json<DiaryActionReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_diary_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_post_narrate_stop(State(st): State<AppState>) -> Response {
    let b = st.backend.clone();
    let req = NarrateReq {
        action: Some("stop".to_string()),
        ..Default::default()
    };
    let res = tokio::task::spawn_blocking(move || b.on_narrate_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_post_calendar(
    State(st): State<AppState>,
    Json(req): Json<CalendarConfigReq>,
) -> Response {
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_calendar_action(req))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(mut obj) => {
            if let Some(map) = obj.as_object_mut() {
                map.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(obj)).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response(),
    }
}

async fn handle_post_settings(
    State(st): State<AppState>,
    Json(req): Json<SettingsPatchReq>,
) -> Response {
    if let Err(err) = validate_settings_patch(&req) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"ok": false, "error": err})),
        )
            .into_response();
    }
    let b = st.backend.clone();
    let res = tokio::task::spawn_blocking(move || b.on_update_settings(req)).await;
    match res {
        Ok(Ok(mut val)) => {
            if let Some(m) = val.as_object_mut() {
                m.insert("ok".to_string(), json!(true));
            }
            (StatusCode::OK, Json(val)).into_response()
        }
        Ok(Err(e)) => {
            let status = if e.contains("Invalid") || e.contains("range") || e.contains("不正") {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            };
            (status, Json(json!({"ok": false, "error": e}))).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"ok": false, "error": e.to_string()})),
        )
            .into_response(),
    }
}

async fn handle_get_mcp(State(st): State<AppState>, headers: HeaderMap) -> Response {
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    if !crate::mcp_server::is_allowed_mcp_origin(origin) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"ok": false, "error": "Forbidden Origin: loopback only"})),
        )
            .into_response();
    }
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, "no-store")],
        Json(crate::mcp_server::mcp_discovery_document(st.http_port)),
    )
        .into_response()
}

async fn handle_post_mcp(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    if !crate::mcp_server::is_allowed_mcp_origin(origin) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": {
                    "code": -32600,
                    "message": "Forbidden Origin: loopback only"
                }
            })),
        )
            .into_response();
    }
    // Reject oversized bodies immediately on the async edge without consuming a blocking thread.
    if body.len() > crate::mcp_server::MAX_MCP_BODY_BYTES {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": {
                    "code": -32600,
                    "message": format!(
                        "Request body exceeds maximum size ({} bytes).",
                        crate::mcp_server::MAX_MCP_BODY_BYTES
                    )
                }
            })),
        )
            .into_response();
    }
    let b = st.backend.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        crate::mcp_server::handle_mcp_json_body(b.as_ref(), &body)
    })
    .await
    .unwrap_or_else(|e| {
        crate::mcp_server::McpHttpOutcome::Json(json!({
            "jsonrpc": "2.0",
            "id": null,
            "error": {
                "code": -32603,
                "message": format!("Internal server error: {e}")
            }
        }))
    });

    match outcome {
        crate::mcp_server::McpHttpOutcome::Json(val) => (
            StatusCode::OK,
            [(header::CACHE_CONTROL, "no-store")],
            Json(val),
        )
            .into_response(),
        crate::mcp_server::McpHttpOutcome::Accepted => StatusCode::ACCEPTED.into_response(),
        crate::mcp_server::McpHttpOutcome::PayloadTooLarge(val) => {
            (StatusCode::PAYLOAD_TOO_LARGE, Json(val)).into_response()
        }
    }
}

async fn handle_http_sstp(State(st): State<AppState>, body: String) -> Response {
    let (_, script) = parse_sstp_text(&body);
    if script.is_empty() {
        (StatusCode::BAD_REQUEST, "SSTP/1.4 400 Bad Request\r\n\r\n").into_response()
    } else {
        st.backend.on_speak(&script);
        let n_acts = parse_dialogue(&script).len();
        (
            StatusCode::OK,
            format!("SSTP/1.4 200 OK\r\nCharset: UTF-8\r\nX-Actions: {n_acts}\r\n\r\n"),
        )
            .into_response()
    }
}

async fn bind_loopback_listener(preferred_port: u16) -> std::io::Result<TcpListener> {
    if preferred_port != 0 {
        let addr: SocketAddr = ([127, 0, 0, 1], preferred_port).into();
        if let Ok(listener) = TcpListener::bind(addr).await {
            return Ok(listener);
        }
    }
    let fallback: SocketAddr = ([127, 0, 0, 1], 0).into();
    TcpListener::bind(fallback).await
}

pub struct ServerHandle {
    shutdown_tx: Option<oneshot::Sender<()>>,
    pub http_port: u16,
    pub tcp_port: u16,
}

impl ServerHandle {
    pub fn stop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn start_dual_server(
    backend: Arc<dyn ServerBackend>,
    preferred_http_port: u16,
    preferred_tcp_port: u16,
) -> Result<ServerHandle, String> {
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(u16, u16), String>>();
    let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

    std::thread::Builder::new()
        .name("nanikaai-server".to_string())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .worker_threads(2)
                .build()
            {
                Ok(r) => r,
                Err(e) => {
                    let _ = ready_tx.send(Err(e.to_string()));
                    return;
                }
            };

            rt.block_on(async move {
                let http_listener = match bind_loopback_listener(preferred_http_port).await {
                    Ok(l) => l,
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("HTTP bind failed: {e}")));
                        return;
                    }
                };
                let tcp_listener = match bind_loopback_listener(preferred_tcp_port).await {
                    Ok(l) => l,
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("SSTP TCP bind failed: {e}")));
                        return;
                    }
                };

                let http_port = http_listener.local_addr().map(|a| a.port()).unwrap_or(0);
                let tcp_port = tcp_listener.local_addr().map(|a| a.port()).unwrap_or(0);
                let _ = ready_tx.send(Ok((http_port, tcp_port)));

                let state = AppState {
                    backend: backend.clone(),
                    http_port,
                    tcp_port,
                };
                let router = Router::new()
                    .route("/api/health", get(handle_health))
                    .route("/api/skins", get(handle_skins))
                    .route("/api/providers", get(handle_providers))
                    .route("/api/voices", get(handle_get_voices))
                    .route("/api/backlog", get(handle_get_backlog).post(handle_post_backlog))
                    .route("/api/memos", get(handle_get_memos).post(handle_post_memos))
                    .route("/api/calendar", get(handle_get_calendar).post(handle_post_calendar))
                    .route("/api/narrate", get(handle_get_narrate).post(handle_post_narrate))
                    .route("/api/narrate/kindle", post(handle_post_narrate_kindle))
                    .route("/api/narrate/stop", post(handle_post_narrate_stop))
                    .route("/api/diary", get(handle_get_diary).post(handle_post_diary))
                    .route("/api/knowledge", get(handle_get_knowledge).post(handle_post_knowledge))
                    .route("/api/focus", get(handle_get_focus).post(handle_post_focus))
                    .route("/api/capture", post(handle_post_capture))
                    .route(
                        "/api/briefing",
                        get(handle_get_briefing).post(handle_post_briefing),
                    )
                    .route(
                        "/api/ambient",
                        get(handle_get_ambient).post(handle_post_ambient),
                    )
                    .route(
                        "/api/bond",
                        get(handle_get_bond).post(handle_post_bond),
                    )
                    .route(
                        "/api/commands",
                        get(handle_get_commands).post(handle_post_commands),
                    )
                    .route(
                        "/api/wellness",
                        get(handle_get_wellness).post(handle_post_wellness),
                    )
                    .route(
                        "/api/agent",
                        get(handle_get_agent).post(handle_post_agent),
                    )
                    .route(
                        "/api/agent/security",
                        get(handle_get_agent_security).post(handle_post_agent_security),
                    )
                    .route(
                        "/api/agent/plan",
                        get(handle_get_agent_plan).post(handle_post_agent_plan),
                    )
                    .route(
                        "/api/sentinel/budget",
                        get(handle_get_sentinel_budget).post(handle_post_sentinel_budget),
                    )
                    .route(
                        "/api/routines",
                        get(handle_get_routines).post(handle_post_routines),
                    )
                    .route(
                        "/api/organize",
                        get(handle_get_organize).post(handle_post_organize),
                    )
                    .route(
                        "/api/mcp-hub",
                        get(handle_get_mcp_hub).post(handle_post_mcp_hub),
                    )
                    .route(
                        "/api/models/advisor",
                        get(handle_get_model_advisor).post(handle_post_model_advisor),
                    )
                    .route(
                        "/api/prompts",
                        get(handle_get_prompts).post(handle_post_prompts),
                    )
                    .route(
                        "/api/memory",
                        get(handle_get_memory).post(handle_post_memory),
                    )
                    .route(
                        "/api/workspace",
                        get(handle_get_workspace).post(handle_post_workspace),
                    )
                    .route(
                        "/api/inbox",
                        get(handle_get_inbox).post(handle_post_inbox),
                    )
                    .route("/api/settings", get(handle_get_settings).post(handle_post_settings))
                    .route("/api/speak", post(handle_speak))
                    .route("/api/chat", post(handle_chat))
                    .route("/api/event", post(handle_event))
                    .route("/api/skin", post(handle_switch_skin))
                    .route("/api/provider", post(handle_switch_provider))
                    .route("/api/voice", post(handle_post_voice))
                    .route("/mcp", get(handle_get_mcp).post(handle_post_mcp))
                    .route("/sstp", post(handle_http_sstp))
                    .with_state(state);

                let tcp_backend = backend.clone();
                let tcp_task = tokio::spawn(async move {
                    loop {
                        let Ok((mut stream, _)) = tcp_listener.accept().await else {
                            break;
                        };
                        let b = tcp_backend.clone();
                        tokio::spawn(async move {
                            let mut buf = Vec::with_capacity(4096);
                            let mut tmp = [0u8; 4096];
                            let _ = tokio::time::timeout(std::time::Duration::from_secs(3), async {
                                loop {
                                    match stream.read(&mut tmp).await {
                                        Ok(0) | Err(_) => break,
                                        Ok(n) => {
                                            buf.extend_from_slice(&tmp[..n]);
                                            if buf.windows(4).any(|w| w == b"\r\n\r\n")
                                                || buf.windows(2).any(|w| w == b"\n\n")
                                                || buf.len() > 65536
                                            {
                                                break;
                                            }
                                        }
                                    }
                                }
                            })
                            .await;
                            let txt = match std::str::from_utf8(&buf) {
                                Ok(s) => s.to_string(),
                                Err(_) => SHIFT_JIS.decode(&buf).0.into_owned(),
                            };
                            let (_, script) = parse_sstp_text(&txt);
                            if script.is_empty() {
                                let _ = stream
                                    .write_all(b"SSTP/1.4 400 Bad Request\r\n\r\n")
                                    .await;
                            } else {
                                b.on_speak(&script);
                                let _ = stream
                                    .write_all(b"SSTP/1.4 200 OK\r\nCharset: UTF-8\r\n\r\n")
                                    .await;
                            }
                        });
                    }
                });

                let _ = axum::serve(http_listener, router)
                    .with_graceful_shutdown(async move {
                        let _ = (&mut shutdown_rx).await;
                    })
                    .await;
                tcp_task.abort();
            });
        })
        .map_err(|e| e.to_string())?;

    let (http_port, tcp_port) = ready_rx
        .recv()
        .map_err(|e| format!("Server thread failed to start: {e}"))??;
    Ok(ServerHandle {
        shutdown_tx: Some(shutdown_tx),
        http_port,
        tcp_port,
    })
}
