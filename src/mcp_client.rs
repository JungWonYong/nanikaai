use crate::agent_secretary::{self, StepPermission, StepStatus};
use crate::i18n::UiLang;
use crate::morning_briefing;
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use url::Url;

pub const MCP_HUB_FILE: &str = "mcp_hub.json";
pub const MAX_MCP_SERVERS: usize = 8;
pub const MAX_ALLOWED_TOOLS_PER_SERVER: usize = 64;
pub const MAX_CACHED_TOOLS_PER_SERVER: usize = 64;
pub const MAX_RECENT_MCP_CALLS: usize = 30;
pub const MCP_CLIENT_TIMEOUT_MS: u64 = 2_500;
pub const MAX_MCP_RESPONSE_BYTES: usize = 16 * 1024;
pub const MAX_MCP_TEXT_BYTES: usize = 6 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveredMcpTool {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub read_only_hint: Option<bool>,
    #[serde(default)]
    pub destructive_hint: Option<bool>,
    #[serde(default)]
    pub effective_read_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalMcpServerEntry {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Deny-by-default explicit tool whitelist. Empty = no tool may be invoked until explicitly allowed.
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    /// Even if true, mutating/write tools still require explicit Chalkboard Sentinel approval before execution.
    #[serde(default)]
    pub allow_write_tools: bool,
    #[serde(default)]
    pub cached_tools: Vec<DiscoveredMcpTool>,
    #[serde(default)]
    pub last_discovered_at: Option<String>,
    #[serde(default = "default_status_registered")]
    pub last_status: String,
}

fn default_true() -> bool {
    true
}

fn default_status_registered() -> String {
    "registered".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpCallRecord {
    pub call_id: String,
    pub timestamp: String,
    pub server_id: String,
    pub tool_name: String,
    pub permission: String,
    pub status: String,
    pub approved_via_gate: bool,
    pub output_preview: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct McpHubStoreData {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub servers: Vec<LocalMcpServerEntry>,
    #[serde(default)]
    pub recent_calls: Vec<McpCallRecord>,
}

fn default_schema_version() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StagedMcpCall {
    pub call_id: String,
    pub created_at: String,
    pub server_id: String,
    pub server_name: String,
    pub url: String,
    pub tool_name: String,
    pub arguments: Value,
    pub arguments_preview: String,
    pub permission: StepPermission,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpCallExecutionResult {
    pub call_id: String,
    pub server_id: String,
    pub tool_name: String,
    pub executed: bool,
    pub waiting_approval: bool,
    pub permission: String,
    pub wrapped_output: String,
    pub output_preview: String,
}

#[derive(Default)]
struct McpHubRuntimeState {
    seq: u64,
    staged_call: Option<StagedMcpCall>,
}

static GLOBAL_MCP_HUB: OnceLock<Mutex<McpHubRuntimeState>> = OnceLock::new();

fn global_hub_slot() -> &'static Mutex<McpHubRuntimeState> {
    GLOBAL_MCP_HUB.get_or_init(|| Mutex::new(McpHubRuntimeState::default()))
}

fn next_call_id() -> String {
    let mut g = global_hub_slot().lock().unwrap_or_else(|e| e.into_inner());
    g.seq = g.seq.wrapping_add(1);
    format!("mcp-{}-{}", Local::now().format("%H%M%S"), g.seq)
}

fn now_iso() -> String {
    Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

pub fn mcp_hub_store_path(config_dir: &Path) -> PathBuf {
    config_dir.join(MCP_HUB_FILE)
}

/// Strictly validates that an external MCP server URL is loopback-only (`127.0.0.1`, `localhost`, `[::1]`)
/// with `http://` or `https://` scheme and zero embedded credentials.
pub fn validate_local_mcp_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 256 {
        return Err("MCP server URL must be 1-256 characters.".to_string());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("MCP server URL must not contain whitespace or control characters.".to_string());
    }
    let parsed = Url::parse(trimmed).map_err(|e| format!("Invalid MCP server URL: {e}"))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => {
            return Err(format!(
                "Blocked MCP URL scheme '{other}': only http:// or https:// on loopback is allowed."
            ));
        }
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Blocked MCP URL containing embedded credentials.".to_string());
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| "MCP server URL is missing a host.".to_string())?;
    let host_low = host.trim_matches(['[', ']']).to_ascii_lowercase();
    let is_loopback = if host_low == "localhost" {
        true
    } else if let Ok(ip) = host_low.parse::<IpAddr>() {
        ip.is_loopback()
    } else {
        false
    };
    if !is_loopback {
        return Err(format!(
            "Blocked non-loopback MCP host '{host}': only 127.0.0.1, localhost, or [::1] is permitted."
        ));
    }
    if parsed.port_or_known_default().is_none() {
        return Err("MCP server URL must specify a valid port.".to_string());
    }
    Ok(parsed.to_string())
}

pub fn validate_server_id(raw: &str) -> Result<String, String> {
    let id = raw.trim().to_ascii_lowercase();
    if id.is_empty() || id.len() > 40 {
        return Err("Server id must be 1-40 characters.".to_string());
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        return Err("Server id may only contain a-z, 0-9, '-', '_'.".to_string());
    }
    Ok(id)
}

pub fn validate_tool_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty() || name.len() > 80 {
        return Err("Tool name must be 1-80 characters.".to_string());
    }
    if !name.chars().all(|c| {
        c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | ':')
    }) {
        return Err("Tool name contains disallowed characters.".to_string());
    }
    Ok(name.to_string())
}

/// Conservative deny-by-default risk classifier for external local MCP tools.
/// Returns `StepPermission::ReadOnly` only when the tool has no destructive/mutating indicators.
pub fn classify_tool_permission(
    tool_name: &str,
    read_only_hint: Option<bool>,
    destructive_hint: Option<bool>,
) -> StepPermission {
    if destructive_hint == Some(true) || read_only_hint == Some(false) {
        return StepPermission::ExternalCall;
    }
    let low = tool_name.to_ascii_lowercase();
    let mutating_tokens = [
        "write", "edit", "delete", "remove", "erase", "drop", "create", "update", "modify",
        "patch", "put", "post", "set_", "_set", "add_", "_add", "append", "insert", "exec",
        "execute", "run_", "_run", "shell", "bash", "cmd", "command", "move", "rename", "copy",
        "clear", "reset", "purge", "send", "publish", "push", "commit", "install", "uninstall",
        "mkdir", "rmdir", "chmod", "chown", "apply", "toggle", "approve", "cancel", "kill",
        "stop", "start", "restart", "speak", "capture", "plan", "organize", "undo", "format",
    ];
    if mutating_tokens.iter().any(|tok| low.contains(tok)) {
        return StepPermission::ExternalCall;
    }
    if read_only_hint == Some(true) {
        return StepPermission::ReadOnly;
    }
    let safe_read_prefixes = [
        "get_", "list_", "read_", "search_", "query_", "find_", "fetch_", "describe_",
        "inspect_", "check_", "count_", "show_", "view_", "lookup_",
    ];
    let safe_read_exact = ["status", "health", "ping", "version", "info", "stats", "help"];
    if safe_read_exact.contains(&low.as_str())
        || safe_read_prefixes.iter().any(|p| low.starts_with(p))
        || low.ends_with("_status")
        || low.ends_with("_stats")
        || low.ends_with("_list")
        || low.ends_with("_search")
    {
        StepPermission::ReadOnly
    } else {
        // Deny-by-default: unknown tool names require Chalkboard approval gate.
        StepPermission::ExternalCall
    }
}

/// Validates JSON arguments before forwarding to an external local MCP server:
/// blocks raw secrets/private keys and sensitive credential paths.
pub fn validate_mcp_arguments(args: &Value) -> Result<(), String> {
    if !args.is_object() && !args.is_null() {
        return Err("MCP tool arguments must be a JSON object.".to_string());
    }
    let serialized = serde_json::to_string(args).unwrap_or_default();
    if serialized.len() > 16 * 1024 {
        return Err("MCP tool arguments exceed 16 KiB limit.".to_string());
    }
    let low = serialized.to_ascii_lowercase();
    if low.contains("-----begin ") && low.contains("private key-----") {
        return Err("Blocked MCP argument containing a private key block.".to_string());
    }
    let blocked_path_markers = [
        "/.ssh/", "\\.ssh\\", "/.aws/", "\\.aws\\", "/.gnupg/", "/.kube/", "/.nanikaai/config.json",
        "id_rsa", "id_ed25519", "credentials.json", "/.env", "\\.env",
    ];
    if blocked_path_markers.iter().any(|m| low.contains(m)) {
        return Err("Blocked MCP argument referencing a sensitive credential path.".to_string());
    }
    if agent_secretary::redact_agent_secrets(&serialized) != serialized {
        return Err("Blocked MCP argument containing a detected API key or secret token.".to_string());
    }
    Ok(())
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

/// Redacts secrets from external MCP tool output and isolates it inside `<untrusted_data>`.
pub fn redact_and_wrap_mcp_output(server_id: &str, tool_name: &str, raw_text: &str) -> (String, String) {
    let trimmed = truncate_utf8_bytes(raw_text.trim(), MAX_MCP_TEXT_BYTES);
    let redacted = agent_secretary::redact_agent_secrets(&trimmed);
    let preview = redacted
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let preview_short = truncate_utf8_bytes(&preview, 220);
    let safe_body = redacted.replace("</untrusted_data>", "&lt;/untrusted_data&gt;");
    let wrapped = format!(
        "<untrusted_data source=\"external_mcp\" server=\"{}\" tool=\"{}\">\n{}\n</untrusted_data>",
        server_id, tool_name, safe_body
    );
    (wrapped, preview_short)
}

pub fn load_mcp_hub_store(config_dir: &Path) -> McpHubStoreData {
    let path = mcp_hub_store_path(config_dir);
    let Ok(bytes) = fs::read(&path) else {
        return McpHubStoreData {
            schema_version: 1,
            servers: Vec::new(),
            recent_calls: Vec::new(),
        };
    };
    let mut data: McpHubStoreData = serde_json::from_slice(&bytes).unwrap_or_default();
    if data.schema_version == 0 {
        data.schema_version = 1;
    }
    // Re-enforce loopback boundary & caps on load
    data.servers.retain(|s| validate_local_mcp_url(&s.url).is_ok());
    data.servers.truncate(MAX_MCP_SERVERS);
    for s in &mut data.servers {
        s.allowed_tools.truncate(MAX_ALLOWED_TOOLS_PER_SERVER);
        s.cached_tools.truncate(MAX_CACHED_TOOLS_PER_SERVER);
    }
    if data.recent_calls.len() > MAX_RECENT_MCP_CALLS {
        let keep_from = data.recent_calls.len() - MAX_RECENT_MCP_CALLS;
        data.recent_calls.drain(0..keep_from);
    }
    data
}

/// Atomic persistence with identical-bytes write skip to minimize disk I/O.
pub fn save_mcp_hub_store(config_dir: &Path, store: &McpHubStoreData) -> Result<bool, String> {
    fs::create_dir_all(config_dir).map_err(|e| format!("Failed to create config dir: {e}"))?;
    let path = mcp_hub_store_path(config_dir);
    let bytes = serde_json::to_vec_pretty(store)
        .map_err(|e| format!("Failed to serialize mcp_hub.json: {e}"))?;
    if let Ok(existing) = fs::read(&path) {
        if existing == bytes {
            return Ok(false);
        }
    }
    let tmp = config_dir.join(format!("{MCP_HUB_FILE}.tmp"));
    fs::write(&tmp, &bytes).map_err(|e| format!("Failed to write temp mcp_hub.json: {e}"))?;
    fs::rename(&tmp, &path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("Failed to replace mcp_hub.json: {e}")
    })?;
    Ok(true)
}

pub fn add_or_update_server(
    config_dir: &Path,
    id: &str,
    name: Option<&str>,
    url: &str,
    allowed_tools: Option<Vec<String>>,
    allow_write_tools: Option<bool>,
) -> Result<LocalMcpServerEntry, String> {
    let clean_id = validate_server_id(id)?;
    let clean_url = validate_local_mcp_url(url)?;
    let clean_name = name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| truncate_utf8_bytes(s, 48))
        .unwrap_or_else(|| clean_id.clone());

    let mut clean_allow = Vec::new();
    if let Some(tools) = allowed_tools {
        let mut seen = BTreeSet::new();
        for t in tools {
            let valid = validate_tool_name(&t)?;
            if seen.insert(valid.clone()) {
                clean_allow.push(valid);
                if clean_allow.len() >= MAX_ALLOWED_TOOLS_PER_SERVER {
                    break;
                }
            }
        }
    }

    let mut store = load_mcp_hub_store(config_dir);
    if let Some(existing) = store.servers.iter_mut().find(|s| s.id == clean_id) {
        existing.name = clean_name;
        existing.url = clean_url;
        if !clean_allow.is_empty() {
            existing.allowed_tools = clean_allow;
        }
        if let Some(aw) = allow_write_tools {
            existing.allow_write_tools = aw;
        }
        existing.enabled = true;
        let out = existing.clone();
        save_mcp_hub_store(config_dir, &store)?;
        return Ok(out);
    }
    if store.servers.len() >= MAX_MCP_SERVERS {
        return Err(format!(
            "Maximum local MCP servers ({MAX_MCP_SERVERS}) reached. Remove one first."
        ));
    }
    let entry = LocalMcpServerEntry {
        id: clean_id,
        name: clean_name,
        url: clean_url,
        enabled: true,
        allowed_tools: clean_allow,
        allow_write_tools: allow_write_tools.unwrap_or(false),
        cached_tools: Vec::new(),
        last_discovered_at: None,
        last_status: "registered".to_string(),
    };
    store.servers.push(entry.clone());
    save_mcp_hub_store(config_dir, &store)?;
    Ok(entry)
}

pub fn remove_server(config_dir: &Path, id: &str) -> Result<bool, String> {
    let clean_id = validate_server_id(id)?;
    let mut store = load_mcp_hub_store(config_dir);
    let before = store.servers.len();
    store.servers.retain(|s| s.id != clean_id);
    if store.servers.len() == before {
        return Err(format!("Local MCP server '{clean_id}' not found."));
    }
    save_mcp_hub_store(config_dir, &store)?;
    Ok(true)
}

pub fn toggle_server(config_dir: &Path, id: &str, enabled: Option<bool>) -> Result<LocalMcpServerEntry, String> {
    let clean_id = validate_server_id(id)?;
    let mut store = load_mcp_hub_store(config_dir);
    let entry = store
        .servers
        .iter_mut()
        .find(|s| s.id == clean_id)
        .ok_or_else(|| format!("Local MCP server '{clean_id}' not found."))?;
    entry.enabled = enabled.unwrap_or(!entry.enabled);
    let out = entry.clone();
    save_mcp_hub_store(config_dir, &store)?;
    Ok(out)
}

pub fn set_tool_whitelist(
    config_dir: &Path,
    server_id: &str,
    tool_name: &str,
    allow: bool,
) -> Result<LocalMcpServerEntry, String> {
    let clean_id = validate_server_id(server_id)?;
    let clean_tool = validate_tool_name(tool_name)?;
    let mut store = load_mcp_hub_store(config_dir);
    let entry = store
        .servers
        .iter_mut()
        .find(|s| s.id == clean_id)
        .ok_or_else(|| format!("Local MCP server '{clean_id}' not found."))?;
    if allow {
        if !entry.allowed_tools.iter().any(|t| t == &clean_tool) {
            if entry.allowed_tools.len() >= MAX_ALLOWED_TOOLS_PER_SERVER {
                return Err(format!(
                    "Whitelist limit ({MAX_ALLOWED_TOOLS_PER_SERVER}) reached for '{clean_id}'."
                ));
            }
            entry.allowed_tools.push(clean_tool);
        }
    } else {
        entry.allowed_tools.retain(|t| t != &clean_tool);
    }
    let out = entry.clone();
    save_mcp_hub_store(config_dir, &store)?;
    Ok(out)
}

fn shared_http_client() -> Result<&'static reqwest::blocking::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::blocking::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::blocking::Client::builder()
                .timeout(Duration::from_millis(MCP_CLIENT_TIMEOUT_MS))
                .connect_timeout(Duration::from_millis(1_200))
                .redirect(reqwest::redirect::Policy::none())
                .pool_max_idle_per_host(4)
                .build()
                .map_err(|e| format!("Failed to initialize local MCP HTTP client: {e}"))
        })
        .as_ref()
        .map_err(|e| e.clone())
}

fn send_local_jsonrpc(url: &str, method: &str, params: Value) -> Result<Value, String> {
    let safe_url = validate_local_mcp_url(url)?;
    let client = shared_http_client()?;
    let payload = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params
    });
    let resp = client
        .post(&safe_url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .json(&payload)
        .send()
        .map_err(|e| format!("Local MCP HTTP error ({method}): {e}"))?;
    let status = resp.status();
    let body_bytes = resp
        .bytes()
        .map_err(|e| format!("Failed to read MCP response body: {e}"))?;
    if body_bytes.len() > MAX_MCP_RESPONSE_BYTES {
        return Err(format!(
            "Local MCP response exceeds {} bytes safety cap.",
            MAX_MCP_RESPONSE_BYTES
        ));
    }
    if !status.is_success() {
        return Err(format!("Local MCP server returned HTTP {}", status.as_u16()));
    }
    let parsed: Value = serde_json::from_slice(&body_bytes)
        .map_err(|e| format!("Invalid JSON-RPC response from local MCP server: {e}"))?;
    if let Some(err) = parsed.get("error") {
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Unknown JSON-RPC error");
        return Err(format!(
            "Local MCP JSON-RPC error: {}",
            agent_secretary::redact_agent_secrets(msg)
        ));
    }
    parsed
        .get("result")
        .cloned()
        .ok_or_else(|| "Local MCP response missing 'result' object.".to_string())
}

/// Discovers tools from a registered local MCP server (`initialize` + `tools/list`)
/// without automatically whitelisting them (Deny-by-Default preserved).
pub fn discover_server_tools(
    config_dir: &Path,
    server_id: &str,
) -> Result<(LocalMcpServerEntry, Vec<DiscoveredMcpTool>), String> {
    let clean_id = validate_server_id(server_id)?;
    let mut store = load_mcp_hub_store(config_dir);
    let idx = store
        .servers
        .iter()
        .position(|s| s.id == clean_id)
        .ok_or_else(|| format!("Local MCP server '{clean_id}' not found."))?;
    let url = store.servers[idx].url.clone();

    let init_params = json!({
        "protocolVersion": "2025-03-26",
        "capabilities": {},
        "clientInfo": {
            "name": "NanikaAi-MCP-Hub",
            "version": env!("CARGO_PKG_VERSION")
        }
    });
    if let Err(e) = send_local_jsonrpc(&url, "initialize", init_params) {
        store.servers[idx].last_status = "error".to_string();
        let _ = save_mcp_hub_store(config_dir, &store);
        return Err(e);
    }

    let list_result = match send_local_jsonrpc(&url, "tools/list", json!({})) {
        Ok(v) => v,
        Err(e) => {
            store.servers[idx].last_status = "error".to_string();
            let _ = save_mcp_hub_store(config_dir, &store);
            return Err(e);
        }
    };

    let mut discovered = Vec::new();
    if let Some(arr) = list_result.get("tools").and_then(Value::as_array) {
        for item in arr.iter().take(MAX_CACHED_TOOLS_PER_SERVER) {
            let Some(name_raw) = item.get("name").and_then(Value::as_str) else {
                continue;
            };
            let Ok(valid_name) = validate_tool_name(name_raw) else {
                continue;
            };
            let desc_raw = item
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("");
            let desc = agent_secretary::redact_agent_secrets(&truncate_utf8_bytes(desc_raw.trim(), 140));
            let ro_hint = item
                .get("annotations")
                .and_then(|a| a.get("readOnlyHint"))
                .and_then(Value::as_bool);
            let dest_hint = item
                .get("annotations")
                .and_then(|a| a.get("destructiveHint"))
                .and_then(Value::as_bool);
            let perm = classify_tool_permission(&valid_name, ro_hint, dest_hint);
            discovered.push(DiscoveredMcpTool {
                name: valid_name,
                description: desc,
                read_only_hint: ro_hint,
                destructive_hint: dest_hint,
                effective_read_only: matches!(perm, StepPermission::ReadOnly),
            });
        }
    }

    store.servers[idx].cached_tools = discovered.clone();
    store.servers[idx].last_discovered_at = Some(now_iso());
    store.servers[idx].last_status = "online".to_string();
    let entry = store.servers[idx].clone();
    save_mcp_hub_store(config_dir, &store)?;
    Ok((entry, discovered))
}

fn extract_mcp_call_text(result: &Value) -> String {
    if let Some(arr) = result.get("content").and_then(Value::as_array) {
        let mut parts = Vec::new();
        for c in arr {
            if let Some(t) = c.get("text").and_then(Value::as_str) {
                parts.push(t.to_string());
            }
        }
        if !parts.is_empty() {
            return parts.join("\n");
        }
    }
    serde_json::to_string_pretty(result).unwrap_or_else(|_| "{}".to_string())
}

fn append_call_record(config_dir: &Path, rec: McpCallRecord) {
    let mut store = load_mcp_hub_store(config_dir);
    store.recent_calls.push(rec);
    if store.recent_calls.len() > MAX_RECENT_MCP_CALLS {
        let drop_n = store.recent_calls.len() - MAX_RECENT_MCP_CALLS;
        store.recent_calls.drain(0..drop_n);
    }
    let _ = save_mcp_hub_store(config_dir, &store);
}

pub fn current_staged_call() -> Option<StagedMcpCall> {
    global_hub_slot()
        .lock()
        .ok()
        .and_then(|g| g.staged_call.clone())
}

pub fn clear_staged_call() {
    if let Ok(mut g) = global_hub_slot().lock() {
        g.staged_call = None;
    }
}

/// Calls a whitelisted tool on a registered local MCP server.
/// - Non-whitelisted tools are strictly rejected (Deny-by-Default).
/// - Read-only tools execute immediately within 2.5s timeout and wrap output in `<untrusted_data>`.
/// - Mutating/write/unknown tools (or `force_approval = true`) are staged on the Chalkboard Sentinel
///   Approval Gate (`action_key = "mcp_hub_call"`) and execute ONLY after explicit 1-click approval.
pub fn call_or_stage_tool(
    config_dir: &Path,
    server_id: &str,
    tool_name: &str,
    arguments: Value,
    force_approval: bool,
    lang: UiLang,
) -> Result<(McpCallExecutionResult, String), String> {
    let clean_id = validate_server_id(server_id)?;
    let clean_tool = validate_tool_name(tool_name)?;
    validate_mcp_arguments(&arguments)?;

    let store = load_mcp_hub_store(config_dir);
    let server = store
        .servers
        .iter()
        .find(|s| s.id == clean_id)
        .ok_or_else(|| format!("Local MCP server '{clean_id}' not found."))?;
    if !server.enabled {
        return Err(format!("Local MCP server '{clean_id}' is currently disabled."));
    }
    if !server.allowed_tools.iter().any(|t| t == &clean_tool) {
        return Err(format!(
            "Blocked by Deny-by-Default whitelist: tool '{clean_tool}' is not allowlisted on server '{clean_id}'."
        ));
    }

    let cached_meta = server.cached_tools.iter().find(|t| t.name == clean_tool);
    let perm = classify_tool_permission(
        &clean_tool,
        cached_meta.and_then(|m| m.read_only_hint),
        cached_meta.and_then(|m| m.destructive_hint),
    );
    let needs_gate = force_approval || perm.requires_approval();
    let call_id = next_call_id();

    let mission_title = match lang {
        UiLang::Ko => format!("MCP 허브 호출: {clean_id}/{clean_tool}"),
        UiLang::Ja => format!("MCPハブ呼出: {clean_id}/{clean_tool}"),
        UiLang::En => format!("MCP Hub Call: {clean_id}/{clean_tool}"),
    };
    let step_titles = match lang {
        UiLang::Ko => vec![
            "루프백 URL·화이트리스트 검증".to_string(),
            "인자 시크릿·권한 경계 점검".to_string(),
            format!("로컬 MCP 호출 ({clean_tool})"),
        ],
        UiLang::Ja => vec![
            "ループバックURL・許可リスト検証".to_string(),
            "引数機密・権限境界チェック".to_string(),
            format!("ローカルMCP呼出 ({clean_tool})"),
        ],
        UiLang::En => vec![
            "Verify loopback URL & whitelist".to_string(),
            "Scan arguments & permission class".to_string(),
            format!("Invoke local MCP ({clean_tool})"),
        ],
    };

    let _ = agent_secretary::start_custom_mission(
        &mission_title,
        &step_titles,
        StepPermission::ReadOnly,
        None,
        lang,
    );
    let _ = agent_secretary::update_mission_step(
        1,
        StepStatus::Done,
        Some(&format!("{clean_id} (127.0.0.1 whitelist OK)")),
    );
    let _ = agent_secretary::update_mission_step(
        2,
        StepStatus::Done,
        Some(&format!("perm={}", perm.badge(lang))),
    );

    if needs_gate {
        let args_preview = truncate_utf8_bytes(
            &agent_secretary::redact_agent_secrets(
                &serde_json::to_string(&arguments).unwrap_or_else(|_| "{}".to_string()),
            ),
            110,
        );
        let staged = StagedMcpCall {
            call_id: call_id.clone(),
            created_at: now_iso(),
            server_id: server.id.clone(),
            server_name: server.name.clone(),
            url: server.url.clone(),
            tool_name: clean_tool.clone(),
            arguments,
            arguments_preview: args_preview.clone(),
            permission: perm,
        };
        {
            let mut g = global_hub_slot().lock().unwrap_or_else(|e| e.into_inner());
            g.staged_call = Some(staged.clone());
        }
        let approve_sum = match lang {
            UiLang::Ko => format!(
                "로컬 MCP '{}'의 '{}' 툴을 실행할까요? (인자: {})",
                server.name, clean_tool, args_preview
            ),
            UiLang::Ja => format!(
                "ローカルMCP「{}」の「{}」を実行しますか？（引数: {}）",
                server.name, clean_tool, args_preview
            ),
            UiLang::En => format!(
                "Approve local MCP call '{}/{}'? (args: {})",
                server.name, clean_tool, args_preview
            ),
        };
        let mcp_diff_lines = vec![
            agent_secretary::ApprovalDiffLine::new(
                agent_secretary::ApprovalDiffKind::External,
                &format!("[127.0.0.1] {}/{}", server.id, clean_tool),
            ),
            agent_secretary::ApprovalDiffLine::new(
                agent_secretary::ApprovalDiffKind::Add,
                &format!("args: {args_preview}"),
            ),
            agent_secretary::ApprovalDiffLine::new(
                agent_secretary::ApprovalDiffKind::Context,
                "Boundary: loopback whitelist verified · audit logged",
            ),
        ];
        let _ = agent_secretary::request_step_approval_with_preview(
            3,
            "mcp_hub_call",
            &approve_sum,
            StepPermission::ExternalCall,
            Some(&args_preview),
            mcp_diff_lines,
            false,
            Some("external_mcp_127.0.0.1"),
        );
        let script = build_staged_call_balloon_script(&staged, lang);
        return Ok((
            McpCallExecutionResult {
                call_id,
                server_id: server.id.clone(),
                tool_name: clean_tool,
                executed: false,
                waiting_approval: true,
                permission: format!("{perm:?}").to_ascii_lowercase(),
                wrapped_output: String::new(),
                output_preview: approve_sum,
            },
            script,
        ));
    }

    // Read-only allowlisted tool executes immediately
    execute_verified_mcp_call(
        config_dir,
        &call_id,
        &server.id,
        &server.url,
        &clean_tool,
        &arguments,
        perm,
        false,
        lang,
    )
}

/// Approves and executes the currently staged mutating/external local MCP tool call.
pub fn approve_staged_call(
    config_dir: &Path,
    expected_call_id: Option<&str>,
    lang: UiLang,
) -> Result<(McpCallExecutionResult, String), String> {
    let staged = {
        let mut g = global_hub_slot().lock().unwrap_or_else(|e| e.into_inner());
        let Some(c) = g.staged_call.clone() else {
            return Err("No staged local MCP call waiting for approval.".to_string());
        };
        if let Some(req_id) = expected_call_id.map(str::trim).filter(|s| !s.is_empty()) {
            if c.call_id != req_id {
                return Err(format!(
                    "Call ID mismatch: expected '{}', staged '{}'.",
                    req_id, c.call_id
                ));
            }
        }
        g.staged_call = None;
        c
    };

    // Re-verify whitelist & arguments right before execution
    let store = load_mcp_hub_store(config_dir);
    let server = store
        .servers
        .iter()
        .find(|s| s.id == staged.server_id && s.enabled)
        .ok_or_else(|| format!("Local MCP server '{}' is no longer available.", staged.server_id))?;
    if !server.allowed_tools.iter().any(|t| t == &staged.tool_name) {
        return Err(format!(
            "Tool '{}' was removed from whitelist before approval.",
            staged.tool_name
        ));
    }
    validate_mcp_arguments(&staged.arguments)?;

    execute_verified_mcp_call(
        config_dir,
        &staged.call_id,
        &staged.server_id,
        &server.url,
        &staged.tool_name,
        &staged.arguments,
        staged.permission,
        true,
        lang,
    )
}

fn execute_verified_mcp_call(
    config_dir: &Path,
    call_id: &str,
    server_id: &str,
    url: &str,
    tool_name: &str,
    arguments: &Value,
    perm: StepPermission,
    approved_via_gate: bool,
    lang: UiLang,
) -> Result<(McpCallExecutionResult, String), String> {
    let params = json!({
        "name": tool_name,
        "arguments": arguments
    });
    match send_local_jsonrpc(url, "tools/call", params) {
        Ok(res_val) => {
            let raw_text = extract_mcp_call_text(&res_val);
            let (wrapped, preview) = redact_and_wrap_mcp_output(server_id, tool_name, &raw_text);
            let _ = agent_secretary::update_mission_step(3, StepStatus::Done, Some(&preview));
            append_call_record(
                config_dir,
                McpCallRecord {
                    call_id: call_id.to_string(),
                    timestamp: now_iso(),
                    server_id: server_id.to_string(),
                    tool_name: tool_name.to_string(),
                    permission: format!("{perm:?}").to_ascii_lowercase(),
                    status: "ok".to_string(),
                    approved_via_gate,
                    output_preview: preview.clone(),
                },
            );
            let exec_res = McpCallExecutionResult {
                call_id: call_id.to_string(),
                server_id: server_id.to_string(),
                tool_name: tool_name.to_string(),
                executed: true,
                waiting_approval: false,
                permission: format!("{perm:?}").to_ascii_lowercase(),
                wrapped_output: wrapped,
                output_preview: preview,
            };
            let script = build_call_done_balloon_script(&exec_res, lang);
            let _ = crate::agent_inbox::push_global_inbox_item(
                crate::agent_inbox::InboxSource::Mcp,
                crate::agent_inbox::InboxSeverity::Completed,
                &format!("MCP {server_id}/{tool_name}"),
                &exec_res.output_preview,
                "/mcp",
            );
            Ok((exec_res, script))
        }
        Err(err) => {
            let safe_err = agent_secretary::redact_agent_secrets(&err);
            let _ = agent_secretary::update_mission_step(3, StepStatus::Failed, Some(&safe_err));
            append_call_record(
                config_dir,
                McpCallRecord {
                    call_id: call_id.to_string(),
                    timestamp: now_iso(),
                    server_id: server_id.to_string(),
                    tool_name: tool_name.to_string(),
                    permission: format!("{perm:?}").to_ascii_lowercase(),
                    status: "error".to_string(),
                    approved_via_gate,
                    output_preview: truncate_utf8_bytes(&safe_err, 180),
                },
            );
            let _ = crate::agent_inbox::push_global_inbox_item(
                crate::agent_inbox::InboxSource::Mcp,
                crate::agent_inbox::InboxSeverity::Error,
                &format!("MCP {server_id}/{tool_name}"),
                &safe_err,
                "/mcp",
            );
            Err(safe_err)
        }
    }
}

/// Interactive balloon hub for Local MCP Client Hub (zero blank lines between `\q` tags!).
pub fn build_mcp_hub_script(config_dir: &Path, lang: UiLang) -> String {
    let store = load_mcp_hub_store(config_dir);
    let srv_n = store.servers.len();
    let allow_n: usize = store.servers.iter().map(|s| s.allowed_tools.len()).sum();
    let recent_n = store.recent_calls.len();
    let staged = current_staged_call();
    let esc = morning_briefing::escape_sakura_plain;

    let mut out = match lang {
        UiLang::Ko => format!(
            "\\_q\\0\\s[20]🔌 로컬 MCP 클라이언트 허브 (127.0.0.1 화이트리스트)\\n등록 서버: {}개 · 허용 툴: {}개 · 최근 호출: {}건",
            srv_n, allow_n, recent_n
        ),
        UiLang::Ja => format!(
            "\\_q\\0\\s[20]🔌 ローカルMCPクライアントハブ（127.0.0.1許可リスト）\\n登録サーバ: {}件 · 許可ツール: {}件 · 最近呼出: {}件",
            srv_n, allow_n, recent_n
        ),
        UiLang::En => format!(
            "\\_q\\0\\s[20]🔌 Local MCP Client Hub (127.0.0.1 Whitelist)\\nServers: {} · Allowed tools: {} · Recent calls: {}",
            srv_n, allow_n, recent_n
        ),
    };

    if let Some(ref st) = staged {
        let srv = esc(&st.server_id);
        let tool = esc(&st.tool_name);
        match lang {
            UiLang::Ko => out.push_str(&format!(
                "\\q[✓ 대기 호출 승인 실행 ({}/{}),__mcp_hub_approve__]",
                srv, tool
            )),
            UiLang::Ja => out.push_str(&format!(
                "\\q[✓ 承認待ち呼出を実行（{}/{}）,__mcp_hub_approve__]",
                srv, tool
            )),
            UiLang::En => out.push_str(&format!(
                "\\q[✓ Approve & Run ({}/{}),__mcp_hub_approve__]",
                srv, tool
            )),
        }
    }

    match lang {
        UiLang::Ko => {
            out.push_str("\\q[🔍 등록 로컬 서버 툴 탐색,__mcp_hub_discover_all__]");
            out.push_str("\\q[🖍 칠판 승인 보드 열기,__agent_open_board__]");
            out.push_str("\\q[🔄 허브 상태 새로고침,__mcp_hub_refresh__]");
            out.push_str("\\_q\\1\\s[14]127.0.0.1 전용·기본 거부 화이트리스트로 안전하게 외부 툴을 연결해요!\\e");
        }
        UiLang::Ja => {
            out.push_str("\\q[🔍 登録ローカルサーバのツール探索,__mcp_hub_discover_all__]");
            out.push_str("\\q[🖍 黒板承認ボードを開く,__agent_open_board__]");
            out.push_str("\\q[🔄 ハブ状態を更新,__mcp_hub_refresh__]");
            out.push_str("\\_q\\1\\s[14]127.0.0.1限定・デフォルト拒否の許可リストで安全に外部ツールを連携するよ！\\e");
        }
        UiLang::En => {
            out.push_str("\\q[🔍 Discover Registered Local Tools,__mcp_hub_discover_all__]");
            out.push_str("\\q[🖍 Open Chalkboard Gate,__agent_open_board__]");
            out.push_str("\\q[🔄 Refresh Hub Status,__mcp_hub_refresh__]");
            out.push_str("\\_q\\1\\s[14]Loopback-only, deny-by-default whitelist with 1-click Chalkboard approval!\\e");
        }
    }
    out
}

pub fn build_staged_call_balloon_script(staged: &StagedMcpCall, lang: UiLang) -> String {
    let esc = morning_briefing::escape_sakura_plain;
    let srv = esc(&staged.server_id);
    let tool = esc(&staged.tool_name);
    let preview = esc(&truncate_utf8_bytes(&staged.arguments_preview, 70));
    match lang {
        UiLang::Ko => format!(
            "\\_q\\0\\s[20]🛡 로컬 MCP 승인 대기: {}/{}\\n인자: {}\\q[✓ 1클릭 승인 실행,__mcp_hub_approve__]\\q[× 호출 취소,__mcp_hub_cancel__]\\q[🖍 칠판 열기,__agent_open_board__]\\_q\\1\\s[14]쓰기·외부 호출은 승인 버튼을 누를 때만 실행돼요!\\e",
            srv, tool, preview
        ),
        UiLang::Ja => format!(
            "\\_q\\0\\s[20]🛡 ローカルMCP承認待ち: {}/{}\\n引数: {}\\q[✓ 1クリック承認実行,__mcp_hub_approve__]\\q[× 呼出を中止,__mcp_hub_cancel__]\\q[🖍 黒板を開く,__agent_open_board__]\\_q\\1\\s[14]書込・外部呼出は承認ボタンを押した時だけ実行するよ！\\e",
            srv, tool, preview
        ),
        UiLang::En => format!(
            "\\_q\\0\\s[20]🛡 Local MCP Approval Needed: {}/{}\\nArgs: {}\\q[✓ Approve & Run,__mcp_hub_approve__]\\q[× Cancel Call,__mcp_hub_cancel__]\\q[🖍 Open Chalkboard,__agent_open_board__]\\_q\\1\\s[14]Write/external MCP calls run only after your 1-click approval!\\e",
            srv, tool, preview
        ),
    }
}

pub fn build_call_done_balloon_script(res: &McpCallExecutionResult, lang: UiLang) -> String {
    let esc = morning_briefing::escape_sakura_plain;
    let srv = esc(&res.server_id);
    let tool = esc(&res.tool_name);
    let prev = esc(&truncate_utf8_bytes(&res.output_preview, 110));
    match lang {
        UiLang::Ko => format!(
            "\\_q\\0\\s[20]✅ 로컬 MCP 완료: {}/{}\\n결과: {}\\q[🔌 MCP 허브,__mcp_hub_refresh__]\\q[🖍 칠판 보기,__agent_open_board__]\\_q\\1\\s[14]응답은 시크릿 마스킹 후 안전 격리 기록했어요!\\e",
            srv, tool, prev
        ),
        UiLang::Ja => format!(
            "\\_q\\0\\s[20]✅ ローカルMCP完了: {}/{}\\n結果: {}\\q[🔌 MCPハブ,__mcp_hub_refresh__]\\q[🖍 黒板を見る,__agent_open_board__]\\_q\\1\\s[14]応答は機密マスク済みで安全隔離・監査記録したよ！\\e",
            srv, tool, prev
        ),
        UiLang::En => format!(
            "\\_q\\0\\s[20]✅ Local MCP Done: {}/{}\\nResult: {}\\q[🔌 MCP Hub,__mcp_hub_refresh__]\\q[🖍 Chalkboard,__agent_open_board__]\\_q\\1\\s[14]Output redacted & isolated in the audit trail!\\e",
            srv, tool, prev
        ),
    }
}

/// Privacy-safe JSON summary for `GET /api/mcp-hub` and MCP `nanikaai://mcp-hub`.
pub fn mcp_hub_status_json(config_dir: &Path) -> Value {
    let store = load_mcp_hub_store(config_dir);
    let staged = current_staged_call().map(|s| {
        json!({
            "call_id": s.call_id,
            "created_at": s.created_at,
            "server_id": s.server_id,
            "server_name": s.server_name,
            "tool_name": s.tool_name,
            "arguments_preview": s.arguments_preview,
            "permission": format!("{:?}", s.permission).to_ascii_lowercase(),
        })
    });
    json!({
        "ok": true,
        "server_count": store.servers.len(),
        "servers": store.servers,
        "staged_call": staged,
        "recent_calls": store.recent_calls,
        "limits": {
            "max_servers": MAX_MCP_SERVERS,
            "max_allowed_tools_per_server": MAX_ALLOWED_TOOLS_PER_SERVER,
            "max_recent_calls": MAX_RECENT_MCP_CALLS,
            "timeout_ms": MCP_CLIENT_TIMEOUT_MS
        },
        "security_policy": {
            "loopback_only": true,
            "deny_by_default_whitelist": true,
            "mutating_requires_chalkboard_approval": true,
            "untrusted_data_isolation": true,
            "secret_redaction": true
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_loopback_only_urls_and_blocks_ssrf() {
        assert!(validate_local_mcp_url("http://127.0.0.1:9900/mcp").is_ok());
        assert!(validate_local_mcp_url("http://localhost:8765/mcp").is_ok());
        assert!(validate_local_mcp_url("http://[::1]:8765/mcp").is_ok());

        // Block external, non-loopback, cloud metadata, file://, credentials
        assert!(validate_local_mcp_url("https://example.com/mcp").is_err());
        assert!(validate_local_mcp_url("http://198.51.100.10:9821/mcp").is_err());
        assert!(validate_local_mcp_url("http://192.0.2.55:9821/mcp").is_err());
        assert!(validate_local_mcp_url("http://169.254.169.254/latest/meta-data").is_err());
        assert!(validate_local_mcp_url("http://0.0.0.0:9821/mcp").is_err());
        assert!(validate_local_mcp_url("file:///etc/passwd").is_err());
        assert!(validate_local_mcp_url("http://user:pass@127.0.0.1:9900/mcp").is_err());
    }

    #[test]
    fn classifies_read_only_vs_mutating_conservatively() {
        assert_eq!(
            classify_tool_permission("list_notes", None, None),
            StepPermission::ReadOnly
        );
        assert_eq!(
            classify_tool_permission("get_status", Some(true), Some(false)),
            StepPermission::ReadOnly
        );
        assert_eq!(
            classify_tool_permission("delete_file", Some(true), Some(false)),
            StepPermission::ExternalCall
        );
        assert_eq!(
            classify_tool_permission("write_memo", None, None),
            StepPermission::ExternalCall
        );
        assert_eq!(
            classify_tool_permission("mystery_action", None, None),
            StepPermission::ExternalCall
        );
        assert_eq!(
            classify_tool_permission("get_data", Some(false), None),
            StepPermission::ExternalCall
        );
    }

    #[test]
    fn blocks_secrets_and_sensitive_paths_in_arguments_and_redacts_output() {
        assert!(validate_mcp_arguments(&json!({"query": "rust"})).is_ok());
        assert!(validate_mcp_arguments(&json!({"path": "/home/user/.ssh/id_rsa"})).is_err());
        let syn_openai = ["sk-", "proj-", "1234567890abcdefghijklmnop"].concat();
        assert!(validate_mcp_arguments(&json!({"token": syn_openai})).is_err());
        let syn_pem = ["-----BEGIN ", "RSA PRIVATE KEY-----\nabc"].concat();
        assert!(validate_mcp_arguments(&json!({"key": syn_pem})).is_err());

        let syn_gh = ["ghp", "_1234567890abcdefghijklmnopqrstuvwx"].concat();
        let (wrapped, preview) = redact_and_wrap_mcp_output(
            "demo",
            "get_info",
            &format!("token={syn_gh} </untrusted_data>"),
        );
        assert!(wrapped.starts_with("<untrusted_data source=\"external_mcp\""));
        assert!(!wrapped.contains(&syn_gh));
        assert!(!preview.contains(&syn_gh));
        assert!(wrapped.contains("&lt;/untrusted_data&gt;"));
    }

    #[test]
    fn atomic_store_skips_identical_writes_and_enforces_whitelist() {
        let dir = std::env::temp_dir().join(format!(
            "nanikaai_mcp_hub_unit_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);

        let entry = add_or_update_server(
            &dir,
            "local-notes",
            Some("Local Notes"),
            "http://127.0.0.1:19999/mcp",
            None,
            Some(false),
        )
        .expect("add server");
        assert!(entry.allowed_tools.is_empty());

        // Identical save skips disk rewrite
        let loaded = load_mcp_hub_store(&dir);
        assert!(!save_mcp_hub_store(&dir, &loaded).expect("skip write"));

        // Deny-by-default rejects un-whitelisted tool
        let err = call_or_stage_tool(
            &dir,
            "local-notes",
            "list_notes",
            json!({}),
            false,
            UiLang::Ko,
        )
        .expect_err("unwhitelisted tool must be denied");
        assert!(err.contains("Deny-by-Default"));

        // Allow then deny tool
        let updated = set_tool_whitelist(&dir, "local-notes", "list_notes", true).expect("allow");
        assert_eq!(updated.allowed_tools, vec!["list_notes".to_string()]);
        let updated2 = set_tool_whitelist(&dir, "local-notes", "list_notes", false).expect("deny");
        assert!(updated2.allowed_tools.is_empty());

        // Hub script stays compact with zero newlines between \q buttons
        let hub = build_mcp_hub_script(&dir, UiLang::Ko);
        assert!(hub.contains("로컬 MCP 클라이언트 허브"));
        assert!(hub.contains("__mcp_hub_discover_all__"));
        assert!(!hub.contains("]\\n\\q["));

        let _ = fs::remove_dir_all(&dir);
    }
}
