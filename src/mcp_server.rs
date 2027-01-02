use crate::accessory_utils::sanitize_clipboard_for_ai;
use crate::builtin_tools::is_sensitive_path;
use crate::companion_extras::is_blocked_drop_target;
use crate::narrator::is_narratable_extension;
use crate::sstp_server::{
    BriefingActionReq, CaptureReq, DiaryActionReq, FocusActionReq, KnowledgeActionReq,
    MemoActionReq, NarrateReq, ServerBackend,
};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;
use url::{Host, Url};

/// Current Streamable HTTP Model Context Protocol (MCP) revision supported by NanikaAi.
pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
/// All MCP protocol revisions accepted during `initialize` negotiation.
pub const MCP_SUPPORTED_VERSIONS: &[&str] = &["2025-03-26", "2024-11-05"];
/// Maximum accepted JSON-RPC request body size (128 KiB) to prevent memory DoS.
pub const MAX_MCP_BODY_BYTES: usize = 128 * 1024;

const MAX_SPEAK_CHARS: usize = 2000;
const MAX_MEMO_CHARS: usize = 300;
const MAX_NARRATE_TEXT_CHARS: usize = 20_000;
const MAX_DIARY_TASKS: usize = 12;

/// HTTP-level outcome produced by the MCP JSON-RPC dispatcher.
#[derive(Debug, Clone, PartialEq)]
pub enum McpHttpOutcome {
    /// Standard JSON-RPC 2.0 response (`200 OK`, `application/json`).
    Json(Value),
    /// Notification acknowledged without body (`202 Accepted`).
    Accepted,
    /// Payload exceeded `MAX_MCP_BODY_BYTES` (`413 Payload Too Large`).
    PayloadTooLarge(Value),
}

/// Validates an incoming HTTP `Origin` header for local MCP security (DNS rebinding / CSRF guard).
///
/// Native MCP clients (CLIs, desktop IDEs, local agents) typically omit `Origin`, which is allowed.
/// If a browser sends an `Origin` header, only explicit loopback origins (`localhost`, `127.0.0.1`, `[::1]`)
/// are accepted.
pub fn is_allowed_mcp_origin(origin: Option<&str>) -> bool {
    let Some(raw) = origin.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    if raw.eq_ignore_ascii_case("null") {
        return false;
    }
    let Ok(parsed) = Url::parse(raw) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    match parsed.host() {
        Some(Host::Domain(dom)) => dom.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Recursively strips secret or credential-bearing keys from JSON returned to MCP clients.
pub fn strip_sensitive_fields(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|k, _| {
                let low = k.to_ascii_lowercase();
                !matches!(
                    low.as_str(),
                    "api_key"
                        | "apikey"
                        | "ics_urls"
                        | "secret"
                        | "client_secret"
                        | "access_token"
                        | "refresh_token"
                        | "auth_token"
                        | "token"
                        | "authorization"
                        | "webhook"
                        | "webhook_url"
                        | "private_key"
                        | "password"
                )
            });
            for v in map.values_mut() {
                strip_sensitive_fields(v);
            }
        }
        Value::Array(arr) => {
            for item in arr.iter_mut() {
                strip_sensitive_fields(item);
            }
        }
        _ => {}
    }
}

/// Returns discovery metadata and a ready-to-paste client configuration snippet for `GET /mcp`.
pub fn mcp_discovery_document(http_port: u16) -> Value {
    let endpoint = format!("http://127.0.0.1:{http_port}/mcp");
    let tool_names: Vec<String> = mcp_tools_catalog()
        .into_iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str).map(String::from))
        .collect();
    let resource_uris: Vec<String> = mcp_resources_catalog()
        .into_iter()
        .filter_map(|r| r.get("uri").and_then(Value::as_str).map(String::from))
        .collect();
    json!({
        "ok": true,
        "name": "nanikaai",
        "version": env!("CARGO_PKG_VERSION"),
        "protocol_version": MCP_PROTOCOL_VERSION,
        "supported_protocol_versions": MCP_SUPPORTED_VERSIONS,
        "transport": "streamable-http",
        "endpoint": endpoint,
        "loopback_only": true,
        "tool_count": tool_names.len(),
        "tools": tool_names,
        "resource_count": resource_uris.len(),
        "resources": resource_uris,
        "client_config": {
            "mcpServers": {
                "nanikaai": {
                    "url": endpoint
                }
            }
        }
    })
}

/// Catalog of safe MCP tools exposed by NanikaAi over loopback HTTP (cached once per process).
pub fn mcp_tools_catalog() -> Vec<Value> {
    static TOOLS: OnceLock<Vec<Value>> = OnceLock::new();
    TOOLS.get_or_init(build_mcp_tools_catalog).clone()
}

fn build_mcp_tools_catalog() -> Vec<Value> {
    vec![
        json!({
            "name": "nanikaai_status",
            "description": "Get NanikaAi desktop mascot health, active skin, AI provider, narration state, and open-book Task Diary progress summary.",
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_speak",
            "description": "Make the NanikaAi desktop mascot speak in its balloon. Provide plain `text` (with optional `speaker` and `expression`) or raw Ukagaka Sakura Script in `script`.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": {
                        "type": "string",
                        "description": "Plain text message for the mascot to speak (max 2000 chars)."
                    },
                    "script": {
                        "type": "string",
                        "description": "Raw Sakura Script (e.g. \\\\0\\\\s[5]Hello!\\\\e). Takes precedence over `text` when provided."
                    },
                    "speaker": {
                        "type": "string",
                        "enum": ["sakura", "kero"],
                        "description": "Speaker scope for plain `text` mode (default: sakura)."
                    },
                    "expression": {
                        "type": "string",
                        "enum": ["neutral", "happy", "smile", "surprised", "sad", "angry", "shy", "thinking"],
                        "description": "Facial expression preset for plain `text` mode."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_diary_plan",
            "description": "Open the illustrated two-page Task Diary window with a title and 1-12 ordered tasks.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": {
                        "type": "string",
                        "description": "Diary heading title."
                    },
                    "tasks": {
                        "type": "array",
                        "items": { "type": "string" },
                        "minItems": 1,
                        "maxItems": 12,
                        "description": "Ordered task titles shown on the left page."
                    }
                },
                "required": ["tasks"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_diary_update",
            "description": "Update a 1-based task's status and execution result in the illustrated Task Diary.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "task_index": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 12,
                        "description": "1-based index of the task to update."
                    },
                    "status": {
                        "type": "string",
                        "enum": ["pending", "running", "done", "failed"],
                        "description": "New task status."
                    },
                    "result": {
                        "type": "string",
                        "description": "Short execution outcome shown on the right page."
                    },
                    "title": {
                        "type": "string",
                        "description": "Optional fallback task title if appending a new row."
                    }
                },
                "required": ["task_index", "status"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_diary_clear",
            "description": "Clear all tasks in the illustrated Task Diary.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_diary_export_markdown",
            "description": "Export the current (or a historical 0-based `history_index`) Task Diary as GitHub-Flavored Markdown with progress bar and full task results.",
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "history_index": {
                        "type": "integer",
                        "minimum": 0,
                        "maximum": 19,
                        "description": "Optional 0-based history index (0 = latest)."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_memo_list",
            "description": "List all saved quick sticky memos.",
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_memo_add",
            "description": "Add a quick sticky memo item (max 300 chars; secrets/credentials are automatically blocked).",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": {
                        "type": "string",
                        "description": "Memo text to save."
                    }
                },
                "required": ["text"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_memo_toggle",
            "description": "Toggle the completion status of a quick sticky memo by its numeric ID.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "Numeric memo ID."
                    }
                },
                "required": ["id"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_narrate",
            "description": "Control emotional voice narration: `start` from raw `text` or a safe local `.txt`/`.md`/`.epub` `path` (with optional `resume: true` bookmark recovery or `start_index`), `pause`, `resume`, `toggle_pause`, `next`/`prev` sentence skip, `stop`, or manage saved bookmarks (`bookmarks`/`clear_bookmark`).",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["start", "stop", "pause", "resume", "toggle_pause", "next", "prev", "bookmarks", "clear_bookmark"],
                        "description": "Narration transport or bookmark action (default: `start`)."
                    },
                    "text": {
                        "type": "string",
                        "description": "Raw text to narrate emotionally."
                    },
                    "path": {
                        "type": "string",
                        "description": "Local path to a `.txt`, `.md`, or `.epub` file (sensitive files are blocked)."
                    },
                    "title": {
                        "type": "string",
                        "description": "Optional display title for raw text narration."
                    },
                    "preset": {
                        "type": "string",
                        "enum": ["auto", "mai", "shino", "sayo", "airi"],
                        "description": "Narrator voice preset."
                    },
                    "start_index": {
                        "type": "integer",
                        "minimum": 0,
                        "description": "Optional 0-based utterance index to begin reading from."
                    },
                    "resume": {
                        "type": "boolean",
                        "description": "If true, resumes from the persisted reading bookmark for this file or title."
                    },
                    "source_key": {
                        "type": "string",
                        "description": "Bookmark source_key to clear when `action` is `clear_bookmark`."
                    },
                    "dry_run": {
                        "type": "boolean",
                        "description": "If true, parses and reports status without audio playback."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_backlog",
            "description": "Read, search, pin, or unpin mascot speech backlog entries (newest first; pinned favorites persist across restarts with secret redaction).",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["list", "search", "pin_latest", "pin", "unpin", "clear_pins"],
                        "description": "Action to perform (default: 'list')."
                    },
                    "query": {
                        "type": "string",
                        "description": "Optional multi-token keyword filter across pinned and recent replies (JA/KO/EN)."
                    },
                    "pinned_only": {
                        "type": "boolean",
                        "description": "When true, return/search pinned favorites only."
                    },
                    "id": {
                        "type": "string",
                        "description": "Pinned entry ID (required for action='unpin')."
                    },
                    "index": {
                        "type": "integer",
                        "minimum": 0,
                        "maximum": 29,
                        "description": "Newest-first backlog index to pin (for action='pin', default: 0)."
                    },
                    "text": {
                        "type": "string",
                        "description": "Optional custom plain text to pin directly (secret lines auto-redacted)."
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 30,
                        "description": "Maximum number of entries to return (default: 10)."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_calendar",
            "description": "Read upcoming calendar events cached by NanikaAi (read-only; secret calendar URLs are never exposed).",
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_knowledge_search",
            "description": "Search the user's registered local markdown/text knowledge folders completely offline (BM25 + CJK 2-gram) and return cited snippets (file#Lline) with secrets filtered out.",
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Search query in Japanese, Korean, or English (max 300 chars)."
                    },
                    "top_k": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 10,
                        "description": "Maximum number of cited snippets to return (default: 5)."
                    }
                },
                "required": ["query"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_focus_stats",
            "description": "Read the user's live Pomodoro timer status and persistent focus streak analytics (today's sessions/minutes, current & best streak days, 7-day trend, recent sessions, and Markdown report).",
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_pomodoro_control",
            "description": "Control the NanikaAi Pomodoro timer (start, pause, toggle, stop, skip), trigger a spoken focus report, or record a completed focus session into persistent daily focus streak stats.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["status", "start", "pause", "toggle", "stop", "skip", "record_session", "report"],
                        "description": "Pomodoro or focus action to perform."
                    },
                    "preset_idx": {
                        "type": "integer",
                        "minimum": 0,
                        "maximum": 4,
                        "description": "Optional Pomodoro preset index (0=25/5, 1=50/10, 2=15/3, 3=45/15, 4=52/17)."
                    },
                    "minutes": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 240,
                        "description": "Focus duration in minutes when `action` is `record_session` (default: 25)."
                    },
                    "label": {
                        "type": "string",
                        "description": "Optional task label when `action` is `record_session` (max 80 chars, secrets redacted)."
                    }
                },
                "required": ["action"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_quick_capture",
            "description": "Deterministically parse multi-line brain-dump notes or bullets offline, automatically redacting lines containing credentials/keys, and dispatch action items into the Open-Book Task Diary and ideas/notes into Quick Sticky Memos.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": {
                        "type": "string",
                        "description": "Multi-line notes, checklist, or bullet list (max 32 KiB)."
                    },
                    "title": {
                        "type": "string",
                        "description": "Optional Task Diary title override (defaults to first Markdown heading or 'Quick Capture')."
                    },
                    "target": {
                        "type": "string",
                        "enum": ["auto", "diary", "memos"],
                        "description": "Routing mode: `auto` splits action items to Task Diary and notes/ideas to Memos; `diary` or `memos` forces all items to one target."
                    },
                    "dry_run": {
                        "type": "boolean",
                        "description": "If true, previews classification and redaction counts without mutating Diary or Memos."
                    }
                },
                "required": ["text"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_morning_briefing",
            "description": "Synthesize today's Ambient Morning Briefing offline from synced calendar events, open quick memos, open-book Task Diary items, and Pomodoro focus streak; optionally display it in the mascot balloon or return GFM Markdown.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["summary", "speak", "markdown"],
                        "description": "Action: `summary` returns structured JSON, `speak` plays the briefing in the mascot balloon, `markdown` returns GFM Markdown."
                    },
                    "lang": {
                        "type": "string",
                        "enum": ["auto", "ja", "ko", "en"],
                        "description": "Optional output language override (default follows NanikaAi UI language)."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_ambient_sound",
            "description": "Control NanikaAi's built-in 100% offline procedural ambient focus soundscape mixer (rain, fireplace, brown_noise, lofi_drone), volume, and Pomodoro focus auto-sync.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["status", "start", "stop", "toggle", "set_preset", "set_volume", "configure"],
                        "description": "Action to perform (default: 'status')."
                    },
                    "preset": {
                        "type": "string",
                        "enum": ["rain", "fireplace", "brown_noise", "lofi_drone"],
                        "description": "Procedural soundscape preset."
                    },
                    "volume": {
                        "type": "number",
                        "minimum": 0.05,
                        "maximum": 1.0,
                        "description": "Playback volume (0.05 to 1.0)."
                    },
                    "sync_pomodoro": {
                        "type": "boolean",
                        "description": "Auto-start on Pomodoro Focus and stop on Break."
                    },
                    "dry_run": {
                        "type": "boolean",
                        "description": "When true, verifies synthesis and state without spawning an OS audio player."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_bond_game",
            "description": "Interact with NanikaAi's per-shell Bond Level (XP/Lv.1-10/badges) and offline 30-second micro-break mini-games (Rock-Paper-Scissors, trivia quiz, giving treats, head-patting).",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["status", "pet", "treat", "rps", "quiz_next", "quiz_answer", "reset"],
                        "description": "Action to perform (default: 'status')."
                    },
                    "choice": {
                        "type": "string",
                        "enum": ["rock", "paper", "scissors"],
                        "description": "User move for action='rps'."
                    },
                    "quiz_id": {
                        "type": "integer",
                        "minimum": 0,
                        "description": "Quiz question ID (for quiz_next override or quiz_answer)."
                    },
                    "choice_idx": {
                        "type": "integer",
                        "minimum": 0,
                        "maximum": 2,
                        "description": "Selected choice index 0..=2 (for action='quiz_answer')."
                    },
                    "lang": {
                        "type": "string",
                        "enum": ["auto", "ja", "ko", "en"],
                        "description": "Optional language override."
                    },
                    "speak": {
                        "type": "boolean",
                        "description": "When true, displays the reaction/game card in the mascot balloon."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_slash_command",
            "description": "Execute a fast offline NanikaAi slash command (/help, /pomo, /ambient, /brief, /memo, /capture, /diary, /bond, /backlog, /pins, /calendar, /quiet, /settings) without invoking an LLM.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": {
                        "type": "string",
                        "description": "Slash command string starting with '/' (e.g., '/help', '/pomo start', '/memo Buy coffee', '/ambient rain')."
                    },
                    "lang": {
                        "type": "string",
                        "enum": ["auto", "ja", "ko", "en"],
                        "description": "Optional UI language override."
                    },
                    "dry_run": {
                        "type": "boolean",
                        "description": "When true, validates and parses the command without mutating state."
                    },
                    "speak": {
                        "type": "boolean",
                        "description": "When true, displays the command output in the mascot balloon."
                    }
                },
                "required": ["command"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_wellness",
            "description": "Manage NanikaAi's opt-in 20-20-20 Eye-Rest, Hydration, and Stretch Micro-Wellness companion (status, configure, toggle, nudge, complete with Bond XP reward, snooze 5m).",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["status", "configure", "toggle", "nudge", "complete", "snooze", "reset_today"],
                        "description": "Action to perform (default: 'status')."
                    },
                    "kind": {
                        "type": "string",
                        "enum": ["eye_rest", "hydrate", "stretch"],
                        "description": "Optional wellness break type."
                    },
                    "enabled": {
                        "type": "boolean",
                        "description": "Enable or disable automatic wellness nudges."
                    },
                    "interval_min": {
                        "type": "integer",
                        "minimum": 10,
                        "maximum": 90,
                        "description": "Interval in minutes between micro-break reminders (10-90)."
                    },
                    "lang": {
                        "type": "string",
                        "enum": ["auto", "ja", "ko", "en"]
                    },
                    "speak": {
                        "type": "boolean",
                        "description": "When true, displays the wellness card in the mascot balloon."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_agent_mission",
            "description": "Drive NanikaAi's AI Secretary Chalkboard window and Engineer Mode (yellow hard hat + chalk + clipboard): run 1-click Secretary playbooks (morning_prep, clipboard_triage, knowledge_audit, daily_wrapup), track custom multi-step progress on the Chalkboard, or request/resolve Sentinel write approvals.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": [
                            "status",
                            "preset",
                            "start",
                            "update_step",
                            "request_approval",
                            "inspect_approval",
                            "approve",
                            "approve_always",
                            "reject",
                            "cancel",
                            "clear_policy",
                            "history",
                            "select_history",
                            "step_history",
                            "clear_history",
                            "open_board",
                            "close_board",
                            "toggle_board",
                            "engineer_mode"
                        ],
                        "description": "Secretary/Chalkboard action to perform (default: 'status')."
                    },
                    "preset": {
                        "type": "string",
                        "enum": ["morning_prep", "clipboard_triage", "knowledge_audit", "daily_wrapup"],
                        "description": "Built-in offline Secretary playbook when action='preset'."
                    },
                    "title": {
                        "type": "string",
                        "description": "Mission title when action='start'."
                    },
                    "steps": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Ordered step labels when action='start'."
                    },
                    "step_id": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "1-based step ID for update_step or request_approval."
                    },
                    "status": {
                        "type": "string",
                        "enum": ["pending", "running", "waiting_approval", "done", "skipped", "failed"],
                        "description": "Target step status for update_step."
                    },
                    "result": {
                        "type": "string",
                        "description": "Concise step outcome note (secrets are auto-redacted)."
                    },
                    "action_key": {
                        "type": "string",
                        "description": "Approval category key (e.g., diary_sync, quick_capture)."
                    },
                    "summary": {
                        "type": "string",
                        "description": "User-facing approval prompt summary for request_approval."
                    },
                    "permission": {
                        "type": "string",
                        "enum": ["read_only", "write_local", "external_call"],
                        "description": "Permission tier for the step."
                    },
                    "preview_lines": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional structured inline diff/impact lines for request_approval (prefixes: '+ ', '~ ', '! ', '= '; secrets auto-redacted)."
                    },
                    "reversible": {
                        "type": "boolean",
                        "description": "Whether the gated action supports safe 1-click Undo/rollback."
                    },
                    "target_scope": {
                        "type": "string",
                        "description": "Short impact scope tag (e.g., 'local_folder', 'clipboard', 'external_mcp_127.0.0.1')."
                    },
                    "clipboard_text": {
                        "type": "string",
                        "description": "Optional text payload for clipboard_triage preset."
                    },
                    "allow_always": {
                        "type": "boolean",
                        "description": "Persist always-allow policy when action='approve'."
                    },
                    "history_index": {
                        "type": "integer",
                        "description": "0-based archived mission index for action='select_history' (omit to return to Live mission)."
                    },
                    "delta": {
                        "type": "integer",
                        "description": "History step delta for action='step_history' (+1 = older, -1 = newer/Live)."
                    },
                    "lang": {
                        "type": "string",
                        "enum": ["auto", "ja", "ko", "en"]
                    },
                    "speak": {
                        "type": "boolean",
                        "description": "When true, speaks a concise Engineer Mode summary in the balloon."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_routines",
            "description": "Manage NanikaAi's opt-in background scheduled AI Secretary routines (status, hub, configure, toggle_master, toggle, run_now, add_custom, remove_custom, reset_defaults). Runs morning prep, notes audit, daily wrap-up, and weekly review on schedule with automatic deferral during quiet/fullscreen/Pomodoro.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": [
                            "status",
                            "hub",
                            "configure",
                            "toggle_master",
                            "toggle",
                            "run_now",
                            "add_custom",
                            "remove_custom",
                            "reset_defaults"
                        ],
                        "description": "Routine scheduler action (default: 'status')."
                    },
                    "id": {
                        "type": "string",
                        "description": "Routine identifier (e.g., morning_routine, midday_notes_audit, evening_wrapup, weekly_review, or custom id)."
                    },
                    "title": {
                        "type": "string",
                        "description": "Display title when adding or renaming a routine."
                    },
                    "preset": {
                        "type": "string",
                        "enum": ["morning_prep", "clipboard_triage", "knowledge_audit", "daily_wrapup"],
                        "description": "Secretary playbook executed when this routine fires."
                    },
                    "cadence": {
                        "type": "string",
                        "enum": [
                            "daily",
                            "weekdays",
                            "weekly_mon",
                            "weekly_tue",
                            "weekly_wed",
                            "weekly_thu",
                            "weekly_fri",
                            "weekly_sat",
                            "weekly_sun"
                        ],
                        "description": "Schedule cadence."
                    },
                    "time": {
                        "type": "string",
                        "description": "Scheduled local time in HH:MM format (00:00..23:59)."
                    },
                    "hour": {
                        "type": "integer",
                        "minimum": 0,
                        "maximum": 23
                    },
                    "minute": {
                        "type": "integer",
                        "minimum": 0,
                        "maximum": 59
                    },
                    "enabled": {
                        "type": "boolean",
                        "description": "Enable/disable master scheduler (when id omitted) or specific routine."
                    },
                    "clipboard_text": {
                        "type": "string",
                        "description": "Optional text payload when running a clipboard_triage routine."
                    },
                    "lang": {
                        "type": "string",
                        "enum": ["auto", "ja", "ko", "en"]
                    },
                    "speak": {
                        "type": "boolean",
                        "description": "When true, shows the routine hub or execution summary in the mascot balloon."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_folder_organizer",
            "description": "Safely organize a user-specified local folder (Downloads, Desktop, Documents, or explicit safe subfolder) with mandatory Dry-Run preview on the Chalkboard, zero-overwrite collision avoidance, and transactional 1-click Undo (~/.nanikaai/agent_undo.json). Strictly blocks system dirs, bare home root, symlinks, .ssh, .aws, .nanikaai, and .env/key files.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["status", "hub", "history", "dry_run", "apply", "undo", "cancel_plan"],
                        "description": "Organizer action (default: 'status'). Always run 'dry_run' before 'apply'."
                    },
                    "path": {
                        "type": "string",
                        "description": "Target subfolder shortcut ('downloads', 'desktop', 'documents') or explicit safe local path for dry_run."
                    },
                    "mode": {
                        "type": "string",
                        "enum": ["category", "date_month"],
                        "description": "Classification mode (default: 'category')."
                    },
                    "plan_id": {
                        "type": "string",
                        "description": "Optional staged dry-run plan_id verification token for 'apply'."
                    },
                    "batch_id": {
                        "type": "string",
                        "description": "Optional batch_id to revert for 'undo' (defaults to latest active batch)."
                    },
                    "lang": {
                        "type": "string",
                        "enum": ["auto", "ja", "ko", "en"]
                    },
                    "speak": {
                        "type": "boolean",
                        "description": "When true, shows preview or completion card in the mascot balloon."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_mcp_hub",
            "description": "Manage and invoke external loopback-only (127.0.0.1 / localhost / [::1]) MCP tool servers with a strict Deny-by-Default tool whitelist, secret argument/output redaction, <untrusted_data> isolation, and Chalkboard Sentinel 1-click approval gate for mutating or unknown tools.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": [
                            "status", "hub", "add_server", "remove_server", "toggle_server",
                            "discover", "discover_all", "allow_tool", "deny_tool",
                            "call_tool", "approve", "cancel"
                        ],
                        "description": "MCP Hub action (default: 'status')."
                    },
                    "server_id": {
                        "type": "string",
                        "description": "Server identifier (a-z, 0-9, '-', '_')."
                    },
                    "name": {
                        "type": "string",
                        "description": "Optional display label for add_server."
                    },
                    "url": {
                        "type": "string",
                        "description": "Loopback-only MCP endpoint URL (http://127.0.0.1:PORT/mcp)."
                    },
                    "allowed_tools": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional explicit tool whitelist for add_server."
                    },
                    "allow_write_tools": {
                        "type": "boolean",
                        "description": "Whether write tools may be staged for Chalkboard approval."
                    },
                    "enabled": {
                        "type": "boolean",
                        "description": "Optional explicit enabled flag for toggle_server."
                    },
                    "tool_name": {
                        "type": "string",
                        "description": "Tool name for allow_tool, deny_tool, or call_tool."
                    },
                    "arguments": {
                        "type": "object",
                        "description": "JSON arguments object passed to call_tool."
                    },
                    "force_approval": {
                        "type": "boolean",
                        "description": "When true, forces Chalkboard approval gate even for read-only tools."
                    },
                    "call_id": {
                        "type": "string",
                        "description": "Optional staged call_id token for approve."
                    },
                    "lang": {
                        "type": "string",
                        "enum": ["auto", "ja", "ko", "en"]
                    },
                    "speak": {
                        "type": "boolean",
                        "description": "When true, shows the MCP Hub or call status in the mascot balloon."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_model_advisor",
            "description": "Diagnose local PC hardware fit (RAM, CPU cores, OS/arch) offline and score or apply approved local Ollama models (gemma4/llama3/devstral/gpt-oss/functiongemma; forbidden models blocked).",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["status", "hub", "apply", "preset"],
                        "description": "Advisor action (default: 'status')."
                    },
                    "model": {
                        "type": "string",
                        "description": "Approved Ollama model ID to apply when action is 'apply'."
                    },
                    "ram_gb": {
                        "type": "number",
                        "description": "Optional simulated system RAM in GB (1-1024) for offline sizing preview."
                    },
                    "cpu_cores": {
                        "type": "integer",
                        "description": "Optional simulated logical CPU cores (1-256)."
                    },
                    "lang": {
                        "type": "string",
                        "enum": ["auto", "ja", "ko", "en"]
                    },
                    "speak": {
                        "type": "boolean",
                        "description": "When true, opens the interactive Hardware Fit Advisor Hub in the mascot balloon."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_sentinel_security",
            "description": "Inspect or revoke Sentinel Always-Allow policies (agent_policy.json), view secret-masked audit logs (agent_audit.json), toggle the Chalkboard Security Inspector view, or export a Markdown security report.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["status", "hub", "board", "toggle_board", "close_security", "revoke", "clear_policies", "clear_audit", "export_markdown"],
                        "description": "Security action (default: 'status')."
                    },
                    "action_key": {
                        "type": "string",
                        "description": "Policy action_key to revoke when action is 'revoke'."
                    },
                    "decision": {
                        "type": "string",
                        "description": "Optional decision filter for audit entries (e.g. 'approved', 'rejected', 'revoked', 'started')."
                    },
                    "limit": {
                        "type": "integer",
                        "description": "Maximum audit entries to return (1-100, default: 20)."
                    },
                    "lang": {
                        "type": "string",
                        "enum": ["auto", "ja", "ko", "en"]
                    },
                    "speak": {
                        "type": "boolean",
                        "description": "When true, shows the compact Sentinel Policy & Audit Hub in the mascot balloon."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_prompt_templates",
            "description": "List, render, run, create/update, or delete reusable local prompt templates (6 built-in presets + persistent custom templates in prompt_templates.json) with {{input}}/{{clipboard}}/{{lang}} expansion.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["list", "hub", "render", "run", "upsert", "delete", "reset_custom"],
                        "description": "Prompt template action (default: 'list')."
                    },
                    "id": {
                        "type": "string",
                        "description": "Template slug id (e.g. 'summarize', 'translate', 'code_review', or custom id)."
                    },
                    "title": {
                        "type": "string",
                        "description": "Display title when action is 'upsert'."
                    },
                    "description": {
                        "type": "string",
                        "description": "Short description when action is 'upsert'."
                    },
                    "category": {
                        "type": "string",
                        "enum": ["writing", "dev", "translate", "meeting", "custom"]
                    },
                    "body": {
                        "type": "string",
                        "description": "Template body supporting {{input}}, {{clipboard}}, and {{lang}}."
                    },
                    "input": {
                        "type": "string",
                        "description": "Input text for 'render' or 'run'."
                    },
                    "clipboard": {
                        "type": "string",
                        "description": "Optional clipboard text fallback for 'render' or 'run'."
                    },
                    "lang": {
                        "type": "string",
                        "enum": ["auto", "ja", "ko", "en"]
                    },
                    "speak": {
                        "type": "boolean",
                        "description": "When true, opens the compact Prompt Templates Hub or preview in the mascot balloon."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_memory",
            "description": "Inspect, search, upsert, delete, clear, or Markdown-export per-shell persistent memories and conversation interests (Inspectable Memory & Interest Vault). Automatically blocks saving API keys/tokens/private keys and masks any legacy secrets.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["list", "hub", "search", "upsert", "delete", "clear", "add_interest", "remove_interest", "clear_interests", "export_markdown"],
                        "description": "Memory vault action (default: 'list')."
                    },
                    "shell_id": {
                        "type": "string",
                        "description": "Optional target shell/ghost id (defaults to active shell)."
                    },
                    "title": {
                        "type": "string",
                        "description": "Memory title for 'upsert' or 'delete'."
                    },
                    "content": {
                        "type": "string",
                        "description": "Memory content for 'upsert' (secrets are rejected)."
                    },
                    "query": {
                        "type": "string",
                        "description": "Keyword filter for 'search' or 'list'."
                    },
                    "topic": {
                        "type": "string",
                        "description": "Conversation interest topic for 'add_interest' or 'remove_interest'."
                    },
                    "page": {
                        "type": "integer",
                        "description": "Hub page index (0 = memories, 1 = interests)."
                    },
                    "lang": {
                        "type": "string",
                        "enum": ["auto", "ja", "ko", "en"]
                    },
                    "speak": {
                        "type": "boolean",
                        "description": "When true, opens the compact Memory & Interest Vault Hub in the mascot balloon."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_workspace",
            "description": "Pin, list, switch, annotate, rescan, unpin, or Markdown-export local project folders as active Workspace Context Anchors (auto-detecting Git branch, tech stack, and file counts without shell spawning; blocks sensitive directories like .ssh/.env and secrets).",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["list", "hub", "active", "pin", "select", "note", "unpin", "scan", "clear", "export_markdown"],
                        "description": "Workspace anchor action (default: 'list')."
                    },
                    "id": {
                        "type": "string",
                        "description": "Anchor id or name for 'select', 'note', 'unpin', or 'scan'."
                    },
                    "name": {
                        "type": "string",
                        "description": "Display name when pinning a workspace folder."
                    },
                    "path": {
                        "type": "string",
                        "description": "Local directory path for 'pin' (sensitive/system dirs are rejected)."
                    },
                    "note": {
                        "type": "string",
                        "description": "Context note attached to the anchor (secrets are rejected)."
                    },
                    "tags": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional short tags (up to 6)."
                    },
                    "set_active": {
                        "type": "boolean",
                        "description": "When true (default), sets the pinned workspace as active."
                    },
                    "page": {
                        "type": "integer",
                        "description": "Hub page index (0 = active anchor, 1 = pinned list)."
                    },
                    "lang": {
                        "type": "string",
                        "enum": ["auto", "ja", "ko", "en"]
                    },
                    "speak": {
                        "type": "boolean",
                        "description": "When true, opens the compact Workspace Context Anchor Hub in the mascot balloon."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_inbox",
            "description": "Inspect, filter, push, mark read, pin, dismiss, clear, or summarize background delegation alerts (routines, Chalkboard approvals, folder organizer, external MCP results) in the secret-redacted Delegation Notification Inbox & Unread Digest.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["list", "hub", "digest", "push", "mark_read", "mark_all_read", "toggle_pin", "dismiss", "clear_read", "clear_all", "open_chalkboard"],
                        "description": "Inbox action (default: 'list')."
                    },
                    "filter": {
                        "type": "string",
                        "enum": ["all", "unread", "pending", "done", "error", "pinned"],
                        "description": "Optional view filter."
                    },
                    "id": {
                        "type": "integer",
                        "description": "Target notification ID for mark_read, toggle_pin, or dismiss."
                    },
                    "read": {
                        "type": "boolean",
                        "description": "Read state for mark_read (default: true)."
                    },
                    "source": {
                        "type": "string",
                        "enum": ["routine", "mission", "organizer", "mcp", "system"],
                        "description": "Source category for 'push'."
                    },
                    "severity": {
                        "type": "string",
                        "enum": ["pending_approval", "completed", "error", "info"],
                        "description": "Severity level for 'push'."
                    },
                    "title": {
                        "type": "string",
                        "description": "Short notification title for 'push' (auto secret-redacted)."
                    },
                    "summary": {
                        "type": "string",
                        "description": "1-line summary for 'push' (auto secret-redacted)."
                    },
                    "action_hint": {
                        "type": "string",
                        "description": "Optional follow-up slash command hint (e.g. '/do risk', '/organize undo')."
                    },
                    "lang": {
                        "type": "string",
                        "enum": ["auto", "ja", "ko", "en"]
                    },
                    "speak": {
                        "type": "boolean",
                        "description": "When true, displays the compact Inbox Hub or Unread Digest in the mascot balloon."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_agent_plan",
            "description": "Stage, customize, toggle skip/include on individual steps, add secret-redacted custom steps, or execute a multi-step Chalkboard Preflight Plan before delegating work.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["status", "hub", "presets", "stage", "toggle_step", "set_step", "set_steps", "select_all", "add_step", "remove_step", "run", "cancel", "open_chalkboard"],
                        "description": "Preflight plan action (default: 'status')."
                    },
                    "preset": {
                        "type": "string",
                        "enum": ["morning_prep", "clipboard_triage", "knowledge_audit", "daily_wrapup"],
                        "description": "Built-in Secretary preset to stage."
                    },
                    "title": {
                        "type": "string",
                        "description": "Custom plan title when staging a custom plan."
                    },
                    "steps": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Step titles when staging a custom plan (prefix with [write] or [external] for Sentinel gating)."
                    },
                    "step_id": {
                        "type": "integer",
                        "description": "1-based step ID for toggle_step, set_step, or remove_step."
                    },
                    "enabled": {
                        "type": "boolean",
                        "description": "Target enabled state for set_step."
                    },
                    "enabled_step_ids": {
                        "type": "array",
                        "items": { "type": "integer" },
                        "description": "Exact list of step IDs to enable for set_steps."
                    },
                    "step_title": {
                        "type": "string",
                        "description": "Title of a custom step to append via add_step."
                    },
                    "permission": {
                        "type": "string",
                        "enum": ["read_only", "write_local", "external_call"],
                        "description": "Permission tier for add_step (default: read_only)."
                    },
                    "clipboard_text": {
                        "type": "string",
                        "description": "Optional clipboard payload when running clipboard_triage preflight."
                    },
                    "lang": {
                        "type": "string",
                        "enum": ["auto", "ja", "ko", "en"]
                    },
                    "speak": {
                        "type": "boolean",
                        "description": "When true, opens the compact Preflight Plan Hub in the mascot balloon."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nanikaai_sentinel_budget",
            "description": "Manage the Sentinel Autonomy Budget (time-boxed & quota-boxed temporary trust lease for Low or Low+Medium local actions) with an always-on Hard Circuit Breaker that strictly blocks High risk, ExternalCall, and sensitive paths.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["status", "hub", "presets", "preset", "grant", "revoke", "check", "open_chalkboard"],
                        "description": "Budget action (default: 'status')."
                    },
                    "preset": {
                        "type": "string",
                        "enum": ["quick_safe", "work_session", "deep_focus"],
                        "description": "Built-in lease preset: quick_safe (15m/5 Low), work_session (30m/10 Low+Med), deep_focus (60m/15 Low+Med)."
                    },
                    "max_risk": {
                        "type": "string",
                        "enum": ["low", "medium"],
                        "description": "Maximum risk ceiling for grant ('high' is structurally forbidden by Hard Circuit Breaker)."
                    },
                    "duration_mins": {
                        "type": "integer",
                        "description": "Lease duration in minutes (1..=120)."
                    },
                    "max_ops": {
                        "type": "integer",
                        "description": "Maximum auto-approved local operations (1..=30)."
                    },
                    "label": {
                        "type": "string",
                        "description": "Optional custom label for the lease."
                    },
                    "reason": {
                        "type": "string",
                        "description": "Optional revoke reason or dry-run check summary."
                    },
                    "action_key": {
                        "type": "string",
                        "description": "Action key to evaluate during dry-run 'check'."
                    },
                    "permission": {
                        "type": "string",
                        "enum": ["read_only", "write_local", "external_call"],
                        "description": "Permission tier for dry-run 'check'."
                    },
                    "risk_level": {
                        "type": "string",
                        "enum": ["low", "medium", "high"],
                        "description": "Risk level for dry-run 'check'."
                    },
                    "target_scope": {
                        "type": "string",
                        "description": "Target scope or path hint for dry-run 'check'."
                    },
                    "lang": {
                        "type": "string",
                        "enum": ["auto", "ja", "ko", "en"]
                    },
                    "speak": {
                        "type": "boolean",
                        "description": "When true, displays the Autonomy Budget Hub in the mascot balloon."
                    }
                },
                "additionalProperties": false
            }
        }),
    ]
}

/// Catalog of read-only MCP resources exposed by NanikaAi (cached once per process).
pub fn mcp_resources_catalog() -> Vec<Value> {
    static RESOURCES: OnceLock<Vec<Value>> = OnceLock::new();
    RESOURCES.get_or_init(build_mcp_resources_catalog).clone()
}

fn build_mcp_resources_catalog() -> Vec<Value> {
    vec![
        json!({
            "uri": "nanikaai://status",
            "name": "NanikaAi Status",
            "description": "Live mascot health, active skin/provider, narration status, and Task Diary summary.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://diary",
            "name": "Open-Book Task Diary",
            "description": "Current multi-step task checklist, progress bar, and execution results.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://memos",
            "name": "Quick Sticky Memos",
            "description": "Saved sticky notes and completion states.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://backlog",
            "name": "Speech Backlog",
            "description": "Recent mascot dialogue history (up to 30 entries) and pinned favorites.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://backlog/pinned",
            "name": "Pinned Speech Backlog Favorites",
            "description": "Persistent pinned mascot dialogue favorites (up to 30 entries, secrets auto-redacted).",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://calendar",
            "name": "Upcoming Calendar Events",
            "description": "Synced upcoming schedule items (secret calendar URLs omitted).",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://knowledge",
            "name": "Offline Local Knowledge Base",
            "description": "Summary of registered local markdown/text knowledge folders, indexed file list, and chunk counts.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://focus/stats",
            "name": "Pomodoro Focus Streak & Stats",
            "description": "Persistent daily focus streak, today's completed Pomodoro sessions/minutes, 7-day trend, and live timer state.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://briefing/today",
            "name": "Ambient Morning Briefing (Today)",
            "description": "Unified offline daily briefing combining today's schedule, open quick memos, Task Diary progress, Pomodoro focus streak, and readiness tip (secrets redacted).",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://ambient",
            "name": "Procedural Ambient Focus Soundscape",
            "description": "Current playback state, preset, volume, Pomodoro sync toggle, and available 100% offline procedural soundscape presets.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://bond",
            "name": "Companion Bond Level & Mini-Game Stats",
            "description": "Per-shell Bond Level (Lv.1-10), XP progress, relationship title, unlocked badges, and mini-game win stats.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://commands",
            "name": "Offline Slash Command Catalog",
            "description": "Full catalog of 18 built-in offline slash commands (/help, /pomo, /ambient, /brief, /memo, /capture, /diary, /bond, /backlog, /pins, /calendar, /quiet, /settings, /wellness, /do, /routine, /organize, /mcp) with aliases and usage.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://wellness",
            "name": "20-20-20 Micro-Wellness Stats",
            "description": "Daily eye-rest, hydration, and stretch counts, wellness streak days, and automatic reminder status.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://agent/missions",
            "name": "AI Secretary Chalkboard & Audit Log",
            "description": "Current AI Secretary Chalkboard mission steps, pending approval gate, Engineer Mode auto-state, always-allowed policy, and secret-masked audit log.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://routines",
            "name": "Scheduled AI Secretary Routines",
            "description": "Opt-in background routine scheduler state, configured morning/midday/evening/weekly schedules, and recent execution logs.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://organizer/history",
            "name": "Folder Organizer Dry-Run & Undo Journal",
            "description": "Staged dry-run folder organization plan and privacy-safe Undo batch history (folder basenames and counts only).",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://mcp-hub",
            "name": "External Local MCP Client Hub",
            "description": "Registered loopback-only local MCP servers, Deny-by-Default tool whitelists, staged Chalkboard approval call, and secret-redacted recent call audit log.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://models/advisor",
            "name": "Local AI Hardware Fit & Model Advisor",
            "description": "Offline hardware profile (RAM, CPU cores, tier) and scored compatibility report for approved local Ollama models.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://agent/security",
            "name": "Sentinel Always-Allow Policies & Secret-Masked Audit Log",
            "description": "Active Sentinel Always-Allow rules (agent_policy.json), secret-redacted audit entries (agent_audit.json), and redaction statistics.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://agent/approval",
            "name": "Sentinel Pending Approval Risk & Inline Diff Preview",
            "description": "Live Chalkboard Sentinel pending approval card with deterministic risk level (low/medium/high), trust score, reversibility badge, and secret-redacted inline diff preview lines.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://prompts",
            "name": "Reusable Prompt Templates & Workflow Macros",
            "description": "Built-in and custom reusable prompt templates (prompt_templates.json) with usage counts, arguments, and secret-redacted previews.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://memory",
            "name": "Inspectable Persistent Memory & Interest Vault",
            "description": "Per-shell persistent memories and conversation interests with automatic secret redaction and capacity metadata.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://workspace",
            "name": "Local Workspace Context Anchors",
            "description": "Pinned local project context anchors (privacy-safe display paths, Git branches, tech stacks, RAG linkage, and redacted notes).",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://inbox",
            "name": "Delegation Notification Inbox & Unread Digest",
            "description": "Unified secret-redacted inbox of background routine completions, Sentinel approval requests, folder organizer runs, and external MCP alerts with unread counters and Markdown digest.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://agent/plan",
            "name": "Chalkboard Multi-Step Preflight Plan",
            "description": "Currently staged multi-step Preflight Plan (per-step enabled/skip checklist, permission & risk badges, Markdown preview) and available preset catalog.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "nanikaai://sentinel/budget",
            "name": "Sentinel Autonomy Budget & Session Trust Lease",
            "description": "Current Sentinel Autonomy Budget status (Fail-Closed default or active time/quota lease, remaining ops/time, Hard Circuit Breaker guardrails, recent secret-masked budget events, and presets).",
            "mimeType": "application/json"
        }),
    ]
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn jsonrpc_error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into()
        }
    })
}

fn tool_ok(summary: impl Into<String>, mut structured: Value) -> Value {
    strip_sensitive_fields(&mut structured);
    let summary_text = summary.into();
    let payload_text = if summary_text.is_empty() {
        serde_json::to_string_pretty(&structured).unwrap_or_else(|_| "{}".to_string())
    } else {
        summary_text
    };
    json!({
        "content": [
            {
                "type": "text",
                "text": payload_text
            }
        ],
        "structuredContent": structured,
        "isError": false
    })
}

fn tool_err(message: impl Into<String>) -> Value {
    let msg = message.into();
    json!({
        "content": [
            {
                "type": "text",
                "text": msg
            }
        ],
        "isError": true
    })
}

fn expression_to_surface(is_kero: bool, expression: Option<&str>) -> i32 {
    let expr = expression.unwrap_or("neutral").trim().to_ascii_lowercase();
    if is_kero {
        match expr.as_str() {
            "happy" | "smile" => 11,
            "surprised" | "sad" | "angry" | "shy" | "thinking" => 12,
            _ => 10,
        }
    } else {
        match expr.as_str() {
            "shy" => 1,
            "surprised" => 3,
            "sad" => 4,
            "happy" | "smile" => 5,
            "thinking" => 6,
            "angry" => 7,
            _ => 0,
        }
    }
}

/// Formats plain text into a safe Sakura Script string without allowing raw control-tag injection.
pub fn format_plain_text_as_sakura_script(
    text: &str,
    speaker: Option<&str>,
    expression: Option<&str>,
) -> String {
    let is_kero = speaker
        .map(str::trim)
        .is_some_and(|s| s.eq_ignore_ascii_case("kero") || s == "1");
    let scope = if is_kero { "\\1" } else { "\\0" };
    let surface = expression_to_surface(is_kero, expression);
    let clipped: String = text
        .trim()
        .chars()
        .filter(|&c| !c.is_control() || c == '\n' || c == '\t')
        .take(MAX_SPEAK_CHARS)
        .collect();
    // Neutralize backslashes in plain-text mode so untrusted text cannot inject Sakura control tags.
    let safe_body = clipped
        .replace('\t', " ")
        .replace('\\', "＼")
        .replace('\n', "\\n");
    format!("{scope}\\s[{surface}]{safe_body}\\e")
}

fn build_status_snapshot(backend: &dyn ServerBackend) -> Value {
    let mut health = backend.get_health();
    let mut narration = backend.get_narration();
    let mut diary = backend.get_diary();
    let mut focus = backend.get_focus();
    strip_sensitive_fields(&mut health);
    strip_sensitive_fields(&mut narration);
    strip_sensitive_fields(&mut diary);
    strip_sensitive_fields(&mut focus);
    let stats = focus.get("stats").cloned().unwrap_or_else(|| json!({}));
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "health": health,
        "narration": narration,
        "diary": {
            "title": diary.get("title").cloned().unwrap_or_else(|| json!("")),
            "progress": diary.get("progress").cloned().unwrap_or_else(|| json!("")),
            "completed": diary.get("completed").cloned().unwrap_or_else(|| json!(0)),
            "total": diary.get("total").cloned().unwrap_or_else(|| json!(0))
        },
        "focus": {
            "today_sessions": stats.get("today_sessions").cloned().unwrap_or_else(|| json!(0)),
            "today_focus_mins": stats.get("today_focus_mins").cloned().unwrap_or_else(|| json!(0)),
            "current_streak_days": stats.get("current_streak_days").cloned().unwrap_or_else(|| json!(0)),
            "best_streak_days": stats.get("best_streak_days").cloned().unwrap_or_else(|| json!(0))
        }
    })
}

fn call_mcp_tool(backend: &dyn ServerBackend, name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "nanikaai_status" => {
            let snap = build_status_snapshot(backend);
            let text = serde_json::to_string_pretty(&snap).unwrap_or_else(|_| "{}".to_string());
            Ok(tool_ok(text, snap))
        }
        "nanikaai_speak" => {
            let raw_script = args
                .get("script")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let raw_text = args
                .get("text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());

            let final_script = if let Some(s) = raw_script {
                if s.chars().count() > MAX_SPEAK_CHARS {
                    return Ok(tool_err(format!(
                        "script exceeds maximum length of {MAX_SPEAK_CHARS} characters"
                    )));
                }
                s.to_string()
            } else if let Some(t) = raw_text {
                if t.chars().count() > MAX_SPEAK_CHARS {
                    return Ok(tool_err(format!(
                        "text exceeds maximum length of {MAX_SPEAK_CHARS} characters"
                    )));
                }
                format_plain_text_as_sakura_script(
                    t,
                    args.get("speaker").and_then(Value::as_str),
                    args.get("expression").and_then(Value::as_str),
                )
            } else {
                return Ok(tool_err("Either `text` or `script` must be non-empty."));
            };

            let actions = backend.on_speak(&final_script);
            let data = json!({
                "spoken": true,
                "action_count": actions.len(),
                "script": final_script
            });
            Ok(tool_ok(
                format!("Queued mascot speech ({} dialogue actions).", actions.len()),
                data,
            ))
        }
        "nanikaai_diary_plan" => {
            let title = args
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);
            let tasks: Vec<String> = args
                .get("tasks")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .take(MAX_DIARY_TASKS)
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default();
            if tasks.is_empty() {
                return Ok(tool_err("`tasks` must contain at least 1 non-empty item."));
            }
            let req = DiaryActionReq {
                action: Some("plan".to_string()),
                title,
                tasks: Some(tasks),
                ..Default::default()
            };
            match backend.on_diary_action(req) {
                Ok(val) => {
                    let prog = val
                        .get("progress")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    Ok(tool_ok(format!("Opened Task Diary: {prog}"), val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_diary_update" => {
            let Some(idx_u64) = args.get("task_index").and_then(Value::as_u64) else {
                return Ok(tool_err("`task_index` (integer 1..=12) is required."));
            };
            if !(1..=MAX_DIARY_TASKS as u64).contains(&idx_u64) {
                return Ok(tool_err(format!(
                    "`task_index` must be between 1 and {MAX_DIARY_TASKS}."
                )));
            }
            let Some(status) = args
                .get("status")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Ok(tool_err(
                    "`status` (`pending` | `running` | `done` | `failed`) is required.",
                ));
            };
            let status_low = status.to_ascii_lowercase();
            if !matches!(
                status_low.as_str(),
                "pending" | "running" | "done" | "failed"
            ) {
                return Ok(tool_err(format!(
                    "Invalid status '{status}': expected pending, running, done, or failed."
                )));
            }
            let req = DiaryActionReq {
                action: Some("update".to_string()),
                task_index: Some(idx_u64 as usize),
                status: Some(status_low),
                result: args
                    .get("result")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_string()),
                title: args
                    .get("title")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_string()),
                ..Default::default()
            };
            match backend.on_diary_action(req) {
                Ok(val) => {
                    let prog = val
                        .get("progress")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    Ok(tool_ok(
                        format!("Updated diary task #{idx_u64}: {prog}"),
                        val,
                    ))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_diary_clear" => {
            let req = DiaryActionReq {
                action: Some("clear".to_string()),
                ..Default::default()
            };
            match backend.on_diary_action(req) {
                Ok(val) => Ok(tool_ok("Cleared Task Diary.", val)),
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_diary_export_markdown" => {
            let hist_idx = args
                .get("history_index")
                .and_then(Value::as_u64)
                .map(|v| (v as usize).min(crate::task_diary::MAX_DIARY_HISTORY - 1));
            let req = DiaryActionReq {
                action: Some("export_markdown".to_string()),
                history_index: hist_idx,
                ..Default::default()
            };
            match backend.on_diary_action(req) {
                Ok(val) => {
                    let md = val
                        .get("markdown")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    Ok(tool_ok(md, val))
                }
                Err(_) => {
                    // Fallback to read-only current diary snapshot if backend uses default trait impl
                    let d = backend.get_diary();
                    let md = d
                        .get("markdown")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    Ok(tool_ok(md, d))
                }
            }
        }
        "nanikaai_memo_list" => {
            let memos = backend.get_memos();
            let text = serde_json::to_string_pretty(&memos).unwrap_or_else(|_| "{}".to_string());
            Ok(tool_ok(text, memos))
        }
        "nanikaai_memo_add" => {
            let Some(text) = args
                .get("text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Ok(tool_err("`text` must be non-empty."));
            };
            if text.chars().count() > MAX_MEMO_CHARS {
                return Ok(tool_err(format!(
                    "Memo text exceeds maximum length of {MAX_MEMO_CHARS} characters."
                )));
            }
            if matches!(sanitize_clipboard_for_ai(text), Err(ref e) if e == "secret_detected") {
                return Ok(tool_err(
                    "Blocked: memo text appears to contain a secret, API key, or private key.",
                ));
            }
            let req = MemoActionReq {
                action: Some("add".to_string()),
                text: Some(text.to_string()),
                id: None,
            };
            match backend.on_memo_action(req) {
                Ok(val) => Ok(tool_ok(format!("Added sticky memo: {text}"), val)),
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_memo_toggle" => {
            let Some(id) = args.get("id").and_then(Value::as_u64).filter(|&i| i > 0) else {
                return Ok(tool_err("`id` (positive integer) is required."));
            };
            let req = MemoActionReq {
                action: Some("toggle".to_string()),
                text: None,
                id: Some(id),
            };
            match backend.on_memo_action(req) {
                Ok(val) => Ok(tool_ok(format!("Toggled sticky memo #{id}."), val)),
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_narrate" => {
            let action = args
                .get("action")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("start")
                .to_ascii_lowercase();
            if matches!(
                action.as_str(),
                "stop" | "pause" | "resume" | "toggle_pause" | "next" | "prev" | "bookmarks" | "clear_bookmark"
            ) {
                let req = NarrateReq {
                    action: Some(action.clone()),
                    source_key: args
                        .get("source_key")
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_string()),
                    ..Default::default()
                };
                return match backend.on_narrate_action(req) {
                    Ok(val) => Ok(tool_ok(format!("Narration action '{action}' completed."), val)),
                    Err(e) => Ok(tool_err(e)),
                };
            }
            if action != "start" {
                return Ok(tool_err(format!(
                    "Invalid action '{action}': expected start, stop, pause, resume, toggle_pause, next, prev, bookmarks, or clear_bookmark."
                )));
            }

            let path_opt = args
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);
            let text_opt = args
                .get("text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);

            if let Some(ref p_str) = path_opt {
                let p = Path::new(p_str);
                if is_sensitive_path(p) || is_blocked_drop_target(p) {
                    return Ok(tool_err(
                        "Blocked: sensitive or credential file paths cannot be narrated.",
                    ));
                }
                if let Ok(canon) = fs::canonicalize(p) {
                    if is_sensitive_path(&canon) || is_blocked_drop_target(&canon) {
                        return Ok(tool_err(
                            "Blocked: resolved target path points to a sensitive or credential file.",
                        ));
                    }
                    if !is_narratable_extension(&canon) {
                        return Ok(tool_err(
                            "Unsupported resolved file extension: only .txt, .md, .markdown, and .epub are allowed.",
                        ));
                    }
                }
                if !is_narratable_extension(p) {
                    return Ok(tool_err(
                        "Unsupported file extension: only .txt, .md, .markdown, and .epub are allowed.",
                    ));
                }
            } else if let Some(ref t) = text_opt {
                if t.chars().count() > MAX_NARRATE_TEXT_CHARS {
                    return Ok(tool_err(format!(
                        "Narration text exceeds maximum length of {MAX_NARRATE_TEXT_CHARS} characters."
                    )));
                }
            } else {
                return Ok(tool_err(
                    "Provide either `text` or `path` (or `action: \"stop\"`).",
                ));
            }

            let preset_opt = args
                .get("preset")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);
            if let Some(ref pr) = preset_opt {
                let low = pr.to_ascii_lowercase();
                if !matches!(
                    low.as_str(),
                    "auto" | "mai" | "shino" | "sayo" | "airi" | "まい" | "天深シノ" | "小夜" | "小夜/sayo" | "みちのくあいり"
                ) {
                    return Ok(tool_err(format!(
                        "Invalid preset '{pr}': expected auto, mai, shino, sayo, or airi."
                    )));
                }
            }

            let req = NarrateReq {
                action: Some("start".to_string()),
                path: path_opt,
                text: text_opt,
                title: args
                    .get("title")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_string()),
                preset: preset_opt,
                episode: None,
                start_index: args
                    .get("start_index")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize),
                resume: args
                    .get("resume")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                source_key: args
                    .get("source_key")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_string()),
                dry_run: args
                    .get("dry_run")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            };
            match backend.on_narrate_action(req) {
                Ok(val) => Ok(tool_ok("Started emotional narration.", val)),
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_backlog" => {
            let action = args
                .get("action")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .unwrap_or_else(|| "list".to_string());
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(10)
                .clamp(1, 30) as usize;
            let query = args.get("query").and_then(Value::as_str);
            let pinned_only = args
                .get("pinned_only")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match action.as_str() {
                "list" | "search" => {
                    let mut raw = crate::sstp_server::filter_backlog_snapshot(
                        backend.get_backlog(),
                        query,
                        pinned_only,
                        Some(limit),
                    );
                    if let Some(obj) = raw.as_object_mut() {
                        let shown = obj
                            .get("matches")
                            .and_then(Value::as_array)
                            .or_else(|| obj.get("entries").and_then(Value::as_array))
                            .map(Vec::len)
                            .unwrap_or(0);
                        obj.insert("returned".to_string(), json!(shown));
                    }
                    let text =
                        serde_json::to_string_pretty(&raw).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(text, raw))
                }
                "pin_latest" | "pin" | "unpin" | "clear_pins" => {
                    let req = crate::sstp_server::BacklogActionReq {
                        action: action.clone(),
                        id: args.get("id").and_then(Value::as_str).map(String::from),
                        index: args
                            .get("index")
                            .and_then(Value::as_u64)
                            .map(|v| v as usize),
                        text: args.get("text").and_then(Value::as_str).map(String::from),
                        query: query.map(String::from),
                        pinned_only: Some(pinned_only),
                        limit: Some(limit),
                    };
                    match backend.on_backlog_action(req) {
                        Ok(val) => {
                            let text = serde_json::to_string_pretty(&val)
                                .unwrap_or_else(|_| "{}".to_string());
                            Ok(tool_ok(text, val))
                        }
                        Err(e) => Ok(tool_err(e)),
                    }
                }
                other => Ok(tool_err(format!(
                    "Invalid `action` '{other}': expected list, search, pin_latest, pin, unpin, or clear_pins."
                ))),
            }
        }
        "nanikaai_calendar" => {
            let mut cal = backend.get_calendar();
            strip_sensitive_fields(&mut cal);
            let text = serde_json::to_string_pretty(&cal).unwrap_or_else(|_| "{}".to_string());
            Ok(tool_ok(text, cal))
        }
        "nanikaai_knowledge_search" => {
            let Some(query) = args
                .get("query")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Ok(tool_err("`query` must be non-empty."));
            };
            if query.chars().count() > 300 {
                return Ok(tool_err("`query` exceeds maximum length of 300 characters."));
            }
            let top_k = args
                .get("top_k")
                .and_then(Value::as_u64)
                .unwrap_or(5)
                .clamp(1, 10) as usize;
            let req = KnowledgeActionReq {
                action: Some("search".to_string()),
                folder: None,
                query: Some(query.to_string()),
                top_k: Some(top_k),
            };
            match backend.on_knowledge_action(req) {
                Ok(mut val) => {
                    strip_sensitive_fields(&mut val);
                    let text =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(text, val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_focus_stats" => {
            let mut val = backend.get_focus();
            strip_sensitive_fields(&mut val);
            let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
            Ok(tool_ok(text, val))
        }
        "nanikaai_pomodoro_control" => {
            let Some(action) = args
                .get("action")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
            else {
                return Ok(tool_err("`action` is required."));
            };
            if !matches!(
                action.as_str(),
                "status" | "start" | "pause" | "toggle" | "stop" | "skip" | "record_session" | "report"
            ) {
                return Ok(tool_err(format!(
                    "Invalid focus action '{action}': expected status, start, pause, toggle, stop, skip, record_session, or report."
                )));
            }
            let preset_idx = args
                .get("preset_idx")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            if let Some(idx) = preset_idx {
                if idx >= crate::accessory_utils::POMODORO_PRESETS.len() {
                    return Ok(tool_err(format!(
                        "Invalid preset_idx {idx}: must be 0..{}.",
                        crate::accessory_utils::POMODORO_PRESETS.len() - 1
                    )));
                }
            }
            let minutes = args.get("minutes").and_then(Value::as_u64).map(|n| n as u32);
            if let Some(m) = minutes {
                if !(crate::focus_stats::MIN_FOCUS_MINS..=crate::focus_stats::MAX_FOCUS_MINS)
                    .contains(&m)
                {
                    return Ok(tool_err(format!(
                        "Invalid minutes {m}: must be {}..={}.",
                        crate::focus_stats::MIN_FOCUS_MINS,
                        crate::focus_stats::MAX_FOCUS_MINS
                    )));
                }
            }
            let label = args
                .get("label")
                .and_then(Value::as_str)
                .map(String::from);
            let req = FocusActionReq {
                action: Some(action),
                minutes,
                label,
                preset_idx,
            };
            match backend.on_focus_action(req) {
                Ok(mut val) => {
                    strip_sensitive_fields(&mut val);
                    let text =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(text, val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_quick_capture" => {
            let Some(text) = args
                .get("text")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            else {
                return Ok(tool_err("`text` must be non-empty."));
            };
            if text.len() > crate::quick_capture::MAX_CAPTURE_BYTES {
                return Ok(tool_err(format!(
                    "`text` exceeds maximum size ({} bytes).",
                    crate::quick_capture::MAX_CAPTURE_BYTES
                )));
            }
            let target = args
                .get("target")
                .and_then(Value::as_str)
                .map(String::from);
            if let Err(err) = crate::quick_capture::CaptureTarget::parse(target.as_deref()) {
                return Ok(tool_err(err));
            }
            let req = CaptureReq {
                text: Some(text.to_string()),
                title: args
                    .get("title")
                    .and_then(Value::as_str)
                    .map(String::from),
                target,
                dry_run: args
                    .get("dry_run")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            };
            match backend.on_capture_action(req) {
                Ok(mut val) => {
                    strip_sensitive_fields(&mut val);
                    let txt =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(txt, val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_morning_briefing" => {
            let action = args
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("summary")
                .trim()
                .to_ascii_lowercase();
            let lang = args
                .get("lang")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase());
            if let Some(ref l) = lang {
                if !crate::i18n::is_valid_ui_language_setting(l) {
                    return Ok(tool_err(
                        "`lang` must be one of: auto, ja, ko, en.",
                    ));
                }
            }
            match action.as_str() {
                "summary" | "preview" => {
                    let req = BriefingActionReq {
                        action: Some("preview".to_string()),
                        lang,
                    };
                    match backend.on_briefing_action(req) {
                        Ok(mut val) => {
                            strip_sensitive_fields(&mut val);
                            let txt = serde_json::to_string_pretty(&val)
                                .unwrap_or_else(|_| "{}".to_string());
                            Ok(tool_ok(txt, val))
                        }
                        Err(_) => {
                            let mut val = backend.get_briefing();
                            strip_sensitive_fields(&mut val);
                            let txt = serde_json::to_string_pretty(&val)
                                .unwrap_or_else(|_| "{}".to_string());
                            Ok(tool_ok(txt, val))
                        }
                    }
                }
                "speak" => {
                    let req = BriefingActionReq {
                        action: Some("speak".to_string()),
                        lang,
                    };
                    match backend.on_briefing_action(req) {
                        Ok(mut val) => {
                            strip_sensitive_fields(&mut val);
                            let txt = serde_json::to_string_pretty(&val)
                                .unwrap_or_else(|_| "{}".to_string());
                            Ok(tool_ok(txt, val))
                        }
                        Err(e) => Ok(tool_err(e)),
                    }
                }
                "markdown" | "export_markdown" => {
                    let req = BriefingActionReq {
                        action: Some("export_markdown".to_string()),
                        lang,
                    };
                    match backend.on_briefing_action(req) {
                        Ok(mut val) => {
                            strip_sensitive_fields(&mut val);
                            let md = val
                                .get("markdown")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            Ok(tool_ok(md, val))
                        }
                        Err(_) => {
                            let mut val = backend.get_briefing();
                            strip_sensitive_fields(&mut val);
                            let md = val
                                .get("markdown")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            Ok(tool_ok(md, val))
                        }
                    }
                }
                other => Ok(tool_err(format!(
                    "Invalid `action` '{other}': expected summary, speak, or markdown."
                ))),
            }
        }
        "nanikaai_ambient_sound" => {
            let req = crate::sstp_server::AmbientActionReq {
                action: args
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("status")
                    .to_string(),
                preset: args.get("preset").and_then(Value::as_str).map(String::from),
                volume: args.get("volume").and_then(Value::as_f64).map(|v| v as f32),
                sync_pomodoro: args.get("sync_pomodoro").and_then(Value::as_bool),
                dry_run: args
                    .get("dry_run")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            };
            match backend.on_ambient_action(req) {
                Ok(val) => {
                    let text =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(text, val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_bond_game" => {
            let req = crate::sstp_server::BondActionReq {
                action: args
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("status")
                    .to_string(),
                choice: args.get("choice").and_then(Value::as_str).map(String::from),
                quiz_id: args
                    .get("quiz_id")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize),
                choice_idx: args
                    .get("choice_idx")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize),
                shell_id: None,
                lang: args.get("lang").and_then(Value::as_str).map(String::from),
                speak: args.get("speak").and_then(Value::as_bool).unwrap_or(false),
            };
            match backend.on_bond_action(req) {
                Ok(val) => {
                    let text =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(text, val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_slash_command" => {
            let cmd = args
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let req = crate::sstp_server::SlashCommandReq {
                command: cmd,
                lang: args.get("lang").and_then(Value::as_str).map(String::from),
                dry_run: args
                    .get("dry_run")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                speak: args.get("speak").and_then(Value::as_bool).unwrap_or(false),
            };
            match backend.on_slash_command(req) {
                Ok(val) => {
                    let text =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(text, val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_wellness" => {
            let req = crate::sstp_server::WellnessActionReq {
                action: args
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("status")
                    .to_string(),
                kind: args.get("kind").and_then(Value::as_str).map(String::from),
                enabled: args.get("enabled").and_then(Value::as_bool),
                interval_min: args
                    .get("interval_min")
                    .and_then(Value::as_u64)
                    .map(|v| v as u32),
                lang: args.get("lang").and_then(Value::as_str).map(String::from),
                speak: args.get("speak").and_then(Value::as_bool).unwrap_or(false),
            };
            match backend.on_wellness_action(req) {
                Ok(val) => {
                    let text =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(text, val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_agent_mission" => {
            let steps = args
                .get("steps")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let preview_lines = args
                .get("preview_lines")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let req = crate::sstp_server::AgentActionReq {
                action: args
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("status")
                    .to_string(),
                preset: args.get("preset").and_then(Value::as_str).map(String::from),
                title: args.get("title").and_then(Value::as_str).map(String::from),
                steps,
                step_id: args
                    .get("step_id")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize),
                status: args.get("status").and_then(Value::as_str).map(String::from),
                result: args.get("result").and_then(Value::as_str).map(String::from),
                action_key: args
                    .get("action_key")
                    .and_then(Value::as_str)
                    .map(String::from),
                summary: args
                    .get("summary")
                    .and_then(Value::as_str)
                    .map(String::from),
                permission: args
                    .get("permission")
                    .and_then(Value::as_str)
                    .map(String::from),
                preview_lines,
                reversible: args.get("reversible").and_then(Value::as_bool),
                target_scope: args
                    .get("target_scope")
                    .and_then(Value::as_str)
                    .map(String::from),
                clipboard_text: args
                    .get("clipboard_text")
                    .and_then(Value::as_str)
                    .map(String::from),
                allow_always: args
                    .get("allow_always")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                history_index: args
                    .get("history_index")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize),
                delta: args
                    .get("delta")
                    .and_then(Value::as_i64)
                    .map(|v| v as isize),
                lang: args.get("lang").and_then(Value::as_str).map(String::from),
                speak: args.get("speak").and_then(Value::as_bool).unwrap_or(false),
            };
            match backend.on_agent_action(req) {
                Ok(val) => {
                    let text =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(text, val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_routines" => {
            let req = crate::sstp_server::RoutineActionReq {
                action: args
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("status")
                    .to_string(),
                id: args.get("id").and_then(Value::as_str).map(String::from),
                title: args.get("title").and_then(Value::as_str).map(String::from),
                preset: args.get("preset").and_then(Value::as_str).map(String::from),
                cadence: args
                    .get("cadence")
                    .and_then(Value::as_str)
                    .map(String::from),
                time: args.get("time").and_then(Value::as_str).map(String::from),
                hour: args
                    .get("hour")
                    .and_then(Value::as_u64)
                    .map(|v| v as u8),
                minute: args
                    .get("minute")
                    .and_then(Value::as_u64)
                    .map(|v| v as u8),
                enabled: args.get("enabled").and_then(Value::as_bool),
                clipboard_text: args
                    .get("clipboard_text")
                    .and_then(Value::as_str)
                    .map(String::from),
                lang: args.get("lang").and_then(Value::as_str).map(String::from),
                speak: args.get("speak").and_then(Value::as_bool).unwrap_or(false),
            };
            match backend.on_routine_action(req) {
                Ok(val) => {
                    let text =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(text, val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_folder_organizer" => {
            let req = crate::sstp_server::OrganizeActionReq {
                action: args
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("status")
                    .to_string(),
                path: args.get("path").and_then(Value::as_str).map(String::from),
                mode: args.get("mode").and_then(Value::as_str).map(String::from),
                plan_id: args.get("plan_id").and_then(Value::as_str).map(String::from),
                batch_id: args
                    .get("batch_id")
                    .and_then(Value::as_str)
                    .map(String::from),
                lang: args.get("lang").and_then(Value::as_str).map(String::from),
                speak: args.get("speak").and_then(Value::as_bool).unwrap_or(false),
            };
            match backend.on_organizer_action(req) {
                Ok(val) => {
                    let text =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(text, val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_mcp_hub" => {
            let allowed_tools = args.get("allowed_tools").and_then(Value::as_array).map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect::<Vec<_>>()
            });
            let req = crate::sstp_server::McpHubActionReq {
                action: args
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("status")
                    .to_string(),
                server_id: args
                    .get("server_id")
                    .and_then(Value::as_str)
                    .map(String::from),
                name: args.get("name").and_then(Value::as_str).map(String::from),
                url: args.get("url").and_then(Value::as_str).map(String::from),
                allowed_tools,
                allow_write_tools: args.get("allow_write_tools").and_then(Value::as_bool),
                enabled: args.get("enabled").and_then(Value::as_bool),
                tool_name: args
                    .get("tool_name")
                    .and_then(Value::as_str)
                    .map(String::from),
                arguments: args.get("arguments").cloned(),
                force_approval: args
                    .get("force_approval")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                call_id: args.get("call_id").and_then(Value::as_str).map(String::from),
                lang: args.get("lang").and_then(Value::as_str).map(String::from),
                speak: args.get("speak").and_then(Value::as_bool).unwrap_or(false),
            };
            match backend.on_mcp_hub_action(req) {
                Ok(val) => {
                    let text =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(text, val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_model_advisor" => {
            let req = crate::sstp_server::ModelAdvisorActionReq {
                action: args
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("status")
                    .to_string(),
                model: args.get("model").and_then(Value::as_str).map(String::from),
                ram_gb: args.get("ram_gb").and_then(Value::as_f64),
                cpu_cores: args
                    .get("cpu_cores")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize),
                lang: args.get("lang").and_then(Value::as_str).map(String::from),
                speak: args.get("speak").and_then(Value::as_bool).unwrap_or(false),
            };
            match backend.on_model_advisor_action(req) {
                Ok(val) => {
                    let text =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(text, val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_sentinel_security" => {
            let req = crate::sstp_server::AgentSecurityActionReq {
                action: args
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("status")
                    .to_string(),
                action_key: args
                    .get("action_key")
                    .and_then(Value::as_str)
                    .map(String::from),
                decision: args
                    .get("decision")
                    .and_then(Value::as_str)
                    .map(String::from),
                limit: args
                    .get("limit")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize),
                lang: args.get("lang").and_then(Value::as_str).map(String::from),
                speak: args.get("speak").and_then(Value::as_bool).unwrap_or(false),
            };
            match backend.on_agent_security_action(req) {
                Ok(val) => {
                    let text =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(text, val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_prompt_templates" => {
            let req = crate::sstp_server::PromptActionReq {
                action: args
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("list")
                    .to_string(),
                id: args.get("id").and_then(Value::as_str).map(String::from),
                title: args.get("title").and_then(Value::as_str).map(String::from),
                description: args
                    .get("description")
                    .and_then(Value::as_str)
                    .map(String::from),
                category: args
                    .get("category")
                    .and_then(Value::as_str)
                    .map(String::from),
                body: args.get("body").and_then(Value::as_str).map(String::from),
                input: args.get("input").and_then(Value::as_str).map(String::from),
                clipboard: args
                    .get("clipboard")
                    .and_then(Value::as_str)
                    .map(String::from),
                lang: args.get("lang").and_then(Value::as_str).map(String::from),
                speak: args.get("speak").and_then(Value::as_bool).unwrap_or(false),
                ..Default::default()
            };
            match backend.on_prompt_action(req) {
                Ok(val) => {
                    let text =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(text, val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_memory" => {
            let req = crate::sstp_server::MemoryActionReq {
                action: args
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("list")
                    .to_string(),
                shell_id: args
                    .get("shell_id")
                    .and_then(Value::as_str)
                    .map(String::from),
                title: args.get("title").and_then(Value::as_str).map(String::from),
                content: args
                    .get("content")
                    .and_then(Value::as_str)
                    .map(String::from),
                query: args.get("query").and_then(Value::as_str).map(String::from),
                topic: args.get("topic").and_then(Value::as_str).map(String::from),
                page: args
                    .get("page")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize),
                lang: args.get("lang").and_then(Value::as_str).map(String::from),
                speak: args.get("speak").and_then(Value::as_bool).unwrap_or(false),
            };
            match backend.on_memory_action(req) {
                Ok(val) => {
                    let text =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(text, val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_workspace" => {
            let tags = args.get("tags").and_then(Value::as_array).map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect::<Vec<_>>()
            });
            let req = crate::sstp_server::WorkspaceActionReq {
                action: args
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("list")
                    .to_string(),
                id: args.get("id").and_then(Value::as_str).map(String::from),
                name: args.get("name").and_then(Value::as_str).map(String::from),
                path: args.get("path").and_then(Value::as_str).map(String::from),
                note: args.get("note").and_then(Value::as_str).map(String::from),
                tags,
                set_active: args.get("set_active").and_then(Value::as_bool),
                page: args
                    .get("page")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize),
                lang: args.get("lang").and_then(Value::as_str).map(String::from),
                speak: args.get("speak").and_then(Value::as_bool).unwrap_or(false),
            };
            match backend.on_workspace_action(req) {
                Ok(mut val) => {
                    redact_workspace_raw_paths(&mut val);
                    let text =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(text, val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_inbox" => {
            let req = crate::sstp_server::InboxActionReq {
                action: args
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("list")
                    .to_string(),
                filter: args.get("filter").and_then(Value::as_str).map(String::from),
                id: args.get("id").and_then(Value::as_u64),
                read: args.get("read").and_then(Value::as_bool),
                source: args.get("source").and_then(Value::as_str).map(String::from),
                severity: args.get("severity").and_then(Value::as_str).map(String::from),
                title: args.get("title").and_then(Value::as_str).map(String::from),
                summary: args.get("summary").and_then(Value::as_str).map(String::from),
                action_hint: args
                    .get("action_hint")
                    .and_then(Value::as_str)
                    .map(String::from),
                lang: args.get("lang").and_then(Value::as_str).map(String::from),
                speak: args.get("speak").and_then(Value::as_bool).unwrap_or(false),
            };
            match backend.on_inbox_action(req) {
                Ok(val) => {
                    let text =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(text, val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_agent_plan" => {
            let req = crate::sstp_server::AgentPlanActionReq {
                action: args
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("status")
                    .to_string(),
                preset: args.get("preset").and_then(Value::as_str).map(String::from),
                title: args.get("title").and_then(Value::as_str).map(String::from),
                steps: args.get("steps").and_then(Value::as_array).map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(String::from)
                        .collect()
                }),
                step_id: args
                    .get("step_id")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize),
                enabled: args.get("enabled").and_then(Value::as_bool),
                enabled_step_ids: args
                    .get("enabled_step_ids")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_u64)
                            .map(|v| v as usize)
                            .collect()
                    }),
                step_title: args
                    .get("step_title")
                    .and_then(Value::as_str)
                    .map(String::from),
                permission: args
                    .get("permission")
                    .and_then(Value::as_str)
                    .map(String::from),
                clipboard_text: args
                    .get("clipboard_text")
                    .and_then(Value::as_str)
                    .map(String::from),
                lang: args.get("lang").and_then(Value::as_str).map(String::from),
                speak: args.get("speak").and_then(Value::as_bool).unwrap_or(false),
            };
            match backend.on_agent_plan_action(req) {
                Ok(val) => {
                    let text =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(text, val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "nanikaai_sentinel_budget" => {
            let req = crate::sstp_server::SentinelBudgetActionReq {
                action: args
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("status")
                    .to_string(),
                preset: args.get("preset").and_then(Value::as_str).map(String::from),
                max_risk: args
                    .get("max_risk")
                    .and_then(Value::as_str)
                    .map(String::from),
                duration_mins: args
                    .get("duration_mins")
                    .and_then(Value::as_u64)
                    .map(|v| v as u32),
                max_ops: args
                    .get("max_ops")
                    .and_then(Value::as_u64)
                    .map(|v| v as u32),
                label: args.get("label").and_then(Value::as_str).map(String::from),
                reason: args.get("reason").and_then(Value::as_str).map(String::from),
                action_key: args
                    .get("action_key")
                    .and_then(Value::as_str)
                    .map(String::from),
                permission: args
                    .get("permission")
                    .and_then(Value::as_str)
                    .map(String::from),
                risk_level: args
                    .get("risk_level")
                    .and_then(Value::as_str)
                    .map(String::from),
                target_scope: args
                    .get("target_scope")
                    .and_then(Value::as_str)
                    .map(String::from),
                lang: args.get("lang").and_then(Value::as_str).map(String::from),
                speak: args.get("speak").and_then(Value::as_bool).unwrap_or(false),
            };
            match backend.on_sentinel_budget_action(req) {
                Ok(val) => {
                    let text =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
                    Ok(tool_ok(text, val))
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        other => Err(format!("Unknown MCP tool: '{other}'")),
    }
}

fn redact_workspace_raw_paths(val: &mut Value) {
    if let Some(obj) = val.as_object_mut() {
        if let Some(active) = obj.get_mut("active").and_then(Value::as_object_mut) {
            active.remove("path");
        }
        if let Some(anchors) = obj.get_mut("anchors").and_then(Value::as_array_mut) {
            for item in anchors {
                if let Some(m) = item.as_object_mut() {
                    m.remove("path");
                }
            }
        }
    }
}

fn read_mcp_resource(backend: &dyn ServerBackend, uri: &str) -> Result<Value, String> {
    let mut payload = match uri {
        "nanikaai://status" => build_status_snapshot(backend),
        "nanikaai://diary" => backend.get_diary(),
        "nanikaai://memos" => backend.get_memos(),
        "nanikaai://backlog" => backend.get_backlog(),
        "nanikaai://backlog/pinned" => {
            let raw = backend.get_backlog();
            let pinned = raw
                .get("pinned")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            json!({
                "pinned_count": pinned.len(),
                "pinned": pinned,
            })
        }
        "nanikaai://calendar" => backend.get_calendar(),
        "nanikaai://knowledge" => {
            let mut k = backend.get_knowledge();
            // Redact raw OS home paths from MCP resource output; expose folder basenames only.
            if let Some(obj) = k.as_object_mut() {
                if let Some(raw_folders) = obj.remove("folders").and_then(|v| v.as_array().cloned()) {
                    let names: Vec<String> = raw_folders
                        .into_iter()
                        .filter_map(|v| {
                            v.as_str().and_then(|s| {
                                Path::new(s)
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .map(String::from)
                            })
                        })
                        .collect();
                    obj.insert("folder_names".to_string(), json!(names));
                }
            }
            k
        }
        "nanikaai://focus/stats" => backend.get_focus(),
        "nanikaai://briefing/today" => backend.get_briefing(),
        "nanikaai://ambient" => backend.get_ambient(),
        "nanikaai://bond" => backend.get_bond(),
        "nanikaai://commands" => backend.get_commands(),
        "nanikaai://wellness" => backend.get_wellness(),
        "nanikaai://agent/missions" => backend.get_agent(),
        "nanikaai://routines" => backend.get_routines(),
        "nanikaai://organizer/history" => backend.get_organizer(),
        "nanikaai://mcp-hub" => backend.get_mcp_hub(),
        "nanikaai://models/advisor" => backend.get_model_advisor(),
        "nanikaai://agent/security" => backend.get_agent_security(),
        "nanikaai://agent/approval" => backend.get_agent_approval(),
        "nanikaai://prompts" => backend.get_prompts(),
        "nanikaai://memory" => backend.get_memory(),
        "nanikaai://workspace" => {
            let mut ws = backend.get_workspace();
            redact_workspace_raw_paths(&mut ws);
            ws
        }
        "nanikaai://inbox" => backend.get_inbox(None),
        "nanikaai://agent/plan" => backend.get_agent_plan(),
        "nanikaai://sentinel/budget" => backend.get_sentinel_budget(),
        _ => return Err(format!("Unknown MCP resource URI: '{uri}'")),
    };
    strip_sensitive_fields(&mut payload);
    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string());
    Ok(json!({
        "contents": [
            {
                "uri": uri,
                "mimeType": "application/json",
                "text": text
            }
        ]
    }))
}

/// Handles a single MCP Streamable HTTP JSON-RPC 2.0 request body safely in pure Rust.
pub fn handle_mcp_json_body(backend: &dyn ServerBackend, raw_body: &[u8]) -> McpHttpOutcome {
    if raw_body.len() > MAX_MCP_BODY_BYTES {
        return McpHttpOutcome::PayloadTooLarge(jsonrpc_error(
            Value::Null,
            -32600,
            format!("Request body exceeds maximum size ({MAX_MCP_BODY_BYTES} bytes)."),
        ));
    }

    let req: Value = match serde_json::from_slice(raw_body) {
        Ok(v) => v,
        Err(_) => {
            return McpHttpOutcome::Json(jsonrpc_error(
                Value::Null,
                -32700,
                "Parse error: invalid JSON payload.",
            ));
        }
    };

    let Some(obj) = req.as_object() else {
        return McpHttpOutcome::Json(jsonrpc_error(
            Value::Null,
            -32600,
            "Invalid Request: expected a JSON-RPC 2.0 object.",
        ));
    };

    let id_opt = obj.get("id").cloned();
    let is_notification = id_opt.is_none();
    if let Some(ref raw_id) = id_opt {
        if !(raw_id.is_string() || raw_id.is_number() || raw_id.is_null()) {
            return McpHttpOutcome::Json(jsonrpc_error(
                Value::Null,
                -32600,
                "Invalid Request: `id` must be a string, number, or null.",
            ));
        }
    }
    let id = id_opt.unwrap_or(Value::Null);

    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return McpHttpOutcome::Json(jsonrpc_error(
            id,
            -32600,
            "Invalid Request: `jsonrpc` must be \"2.0\".",
        ));
    }

    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return McpHttpOutcome::Json(jsonrpc_error(
            id,
            -32600,
            "Invalid Request: string `method` is required.",
        ));
    };

    let empty_params = json!({});
    let params = obj.get("params").unwrap_or(&empty_params);

    // Handle notifications cleanly (202 Accepted when no `id` is attached).
    if method.starts_with("notifications/") {
        if is_notification {
            return McpHttpOutcome::Accepted;
        }
        return McpHttpOutcome::Json(jsonrpc_ok(id, json!({})));
    }

    let response = match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(MCP_PROTOCOL_VERSION);
            let negotiated = if MCP_SUPPORTED_VERSIONS.contains(&requested) {
                requested
            } else {
                MCP_PROTOCOL_VERSION
            };
            jsonrpc_ok(
                id,
                json!({
                    "protocolVersion": negotiated,
                    "capabilities": {
                        "tools": { "listChanged": false },
                        "resources": { "subscribe": false, "listChanged": false },
                        "prompts": { "listChanged": false }
                    },
                    "serverInfo": {
                        "name": "nanikaai",
                        "version": env!("CARGO_PKG_VERSION")
                    },
                    "instructions": "NanikaAi local desktop mascot MCP server (127.0.0.1 only). Use nanikaai_speak to notify the user, nanikaai_diary_plan/update to display live multi-step task progress in the open-book diary, nanikaai_memo_* for sticky notes, and nanikaai_narrate for emotional voice reading."
                }),
            )
        }
        "ping" => jsonrpc_ok(id, json!({})),
        "tools/list" => jsonrpc_ok(id, json!({ "tools": mcp_tools_catalog() })),
        "tools/call" => {
            let Some(tool_name) = params
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return McpHttpOutcome::Json(jsonrpc_error(
                    id,
                    -32602,
                    "Invalid params: `name` is required for tools/call.",
                ));
            };
            let tool_args = params.get("arguments").unwrap_or(&empty_params);
            if !tool_args.is_object() {
                return McpHttpOutcome::Json(jsonrpc_error(
                    id,
                    -32602,
                    "Invalid params: `arguments` must be a JSON object.",
                ));
            }
            match call_mcp_tool(backend, tool_name, tool_args) {
                Ok(result) => jsonrpc_ok(id, result),
                Err(err) => jsonrpc_error(id, -32602, err),
            }
        }
        "resources/list" => jsonrpc_ok(id, json!({ "resources": mcp_resources_catalog() })),
        "resources/read" => {
            let Some(uri) = params
                .get("uri")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return McpHttpOutcome::Json(jsonrpc_error(
                    id,
                    -32602,
                    "Invalid params: `uri` is required for resources/read.",
                ));
            };
            match read_mcp_resource(backend, uri) {
                Ok(result) => jsonrpc_ok(id, result),
                Err(err) => jsonrpc_error(id, -32602, err),
            }
        }
        "prompts/list" => jsonrpc_ok(id, json!({ "prompts": backend.mcp_prompts_list() })),
        "prompts/get" => {
            let Some(name) = params
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return McpHttpOutcome::Json(jsonrpc_error(
                    id,
                    -32602,
                    "Invalid params: `name` is required for prompts/get.",
                ));
            };
            let mut prompt_args = std::collections::BTreeMap::<String, String>::new();
            if let Some(arg_val) = params.get("arguments") {
                let Some(arg_map) = arg_val.as_object() else {
                    return McpHttpOutcome::Json(jsonrpc_error(
                        id,
                        -32602,
                        "Invalid params: `arguments` must be a JSON object.",
                    ));
                };
                for (k, v) in arg_map {
                    let s = if let Some(sv) = v.as_str() {
                        sv.to_string()
                    } else {
                        v.to_string()
                    };
                    prompt_args.insert(k.clone(), s);
                }
            }
            match backend.mcp_prompts_get(name, &prompt_args) {
                Ok(result) => jsonrpc_ok(id, result),
                Err(err) => jsonrpc_error(id, -32602, err),
            }
        }
        other => jsonrpc_error(id, -32601, format!("Method not found: '{other}'")),
    };

    if is_notification {
        McpHttpOutcome::Accepted
    } else {
        McpHttpOutcome::Json(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_engine::AgentReply;
    use crate::dialogue_parser::{parse_dialogue, DialogueAction};
    use std::sync::Mutex;

    struct MockBackend {
        spoken: Mutex<Vec<String>>,
        memos: Mutex<Vec<Value>>,
    }

    impl MockBackend {
        fn new() -> Self {
            Self {
                spoken: Mutex::new(Vec::new()),
                memos: Mutex::new(Vec::new()),
            }
        }
    }

    impl ServerBackend for MockBackend {
        fn get_health(&self) -> Value {
            let mut obj = serde_json::Map::new();
            obj.insert("status".to_string(), json!("ok"));
            obj.insert("provider".to_string(), json!("ollama"));
            obj.insert("model".to_string(), json!("gemma4:e4b"));
            obj.insert(["api", "_key"].concat(), json!("redacted-test"));
            Value::Object(obj)
        }
        fn get_skins(&self) -> Value {
            json!({ "shells": ["neo_default"], "balloons": ["clean_default"] })
        }
        fn get_providers(&self) -> Value {
            json!({ "current": { "provider": "ollama" } })
        }
        fn on_speak(&self, script: &str) -> Vec<DialogueAction> {
            self.spoken.lock().unwrap().push(script.to_string());
            parse_dialogue(script)
        }
        fn on_chat(&self, _message: &str) -> AgentReply {
            AgentReply {
                raw_reply: "\\0ok\\e".to_string(),
                actions: parse_dialogue("\\0ok\\e"),
                used_model: "ollama/gemma4:e4b".to_string(),
                tools_used: Vec::new(),
                offline_fallback: false,
            }
        }
        fn on_event(&self, _event: &str, _detail: &str) -> AgentReply {
            self.on_chat("")
        }
        fn on_switch_skin(
            &self,
            _shell: Option<String>,
            _balloon: Option<String>,
        ) -> Result<Value, String> {
            Ok(json!({ "shell": "neo_default" }))
        }
        fn on_switch_provider(
            &self,
            _provider: String,
            _model: Option<String>,
        ) -> Result<Value, String> {
            Ok(json!({ "provider": "ollama" }))
        }
        fn get_memos(&self) -> Value {
            let list = self.memos.lock().unwrap().clone();
            json!({ "count": list.len(), "memos": list })
        }
        fn on_memo_action(&self, req: MemoActionReq) -> Result<Value, String> {
            let mut guard = self.memos.lock().unwrap();
            match req.action.as_deref().unwrap_or("") {
                "add" => {
                    let id = guard.len() as u64 + 1;
                    guard.push(json!({
                        "id": id,
                        "text": req.text.unwrap_or_default(),
                        "done": false
                    }));
                    Ok(json!({ "count": guard.len(), "memos": *guard }))
                }
                "toggle" => {
                    let id = req.id.unwrap_or(0);
                    for item in guard.iter_mut() {
                        if item.get("id").and_then(Value::as_u64) == Some(id) {
                            let cur = item.get("done").and_then(Value::as_bool).unwrap_or(false);
                            item["done"] = json!(!cur);
                        }
                    }
                    Ok(json!({ "count": guard.len(), "memos": *guard }))
                }
                _ => Err("unsupported".to_string()),
            }
        }
        fn get_calendar(&self) -> Value {
            let fake_ics = format!(
                "https://example.com/calendar/{}/basic.ics",
                ["private", "token"].join("-")
            );
            json!({
                "enabled": true,
                "count": 1,
                "ics_urls": [fake_ics],
                "events": [{ "title": "Standup" }]
            })
        }
        fn on_narrate_action(&self, req: NarrateReq) -> Result<Value, String> {
            if req.action.as_deref() == Some("stop") {
                return Ok(json!({ "stopped": true }));
            }
            Ok(json!({ "active": !req.dry_run, "dry_run": req.dry_run }))
        }
    }

    #[test]
    fn origin_guard_allows_loopback_and_blocks_external() {
        assert!(is_allowed_mcp_origin(None));
        assert!(is_allowed_mcp_origin(Some("")));
        assert!(is_allowed_mcp_origin(Some("http://127.0.0.1:9821")));
        assert!(is_allowed_mcp_origin(Some("http://localhost:3000")));
        assert!(is_allowed_mcp_origin(Some("http://[::1]:8080")));
        assert!(!is_allowed_mcp_origin(Some("null")));
        assert!(!is_allowed_mcp_origin(Some("https://evil.example.com")));
        assert!(!is_allowed_mcp_origin(Some("http://localhost.evil.example")));
        assert!(!is_allowed_mcp_origin(Some("file:///etc/passwd")));
    }

    #[test]
    fn plain_text_speak_escapes_sakura_tags() {
        let s = format_plain_text_as_sakura_script(
            "Build \\![raise,OnEvil] done!\nAll green.",
            Some("sakura"),
            Some("happy"),
        );
        assert!(s.starts_with("\\0\\s[5]"));
        assert!(s.ends_with("\\e"));
        assert!(!s.contains("\\!["));
        assert!(s.contains("\\n"));
    }

    #[test]
    fn initialize_tools_and_secret_redaction_work() {
        let b = MockBackend::new();
        let init_body = br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#;
        let McpHttpOutcome::Json(init_resp) = handle_mcp_json_body(&b, init_body) else {
            panic!("expected json response");
        };
        assert_eq!(init_resp["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(init_resp["result"]["serverInfo"]["name"], "nanikaai");

        let notif_body = br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert_eq!(handle_mcp_json_body(&b, notif_body), McpHttpOutcome::Accepted);

        let status_body = br#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"nanikaai_status","arguments":{}}}"#;
        let McpHttpOutcome::Json(status_resp) = handle_mcp_json_body(&b, status_body) else {
            panic!("expected status json");
        };
        assert_eq!(status_resp["result"]["isError"], false);
        assert!(status_resp["result"]["structuredContent"]["health"]
            .get("api_key")
            .is_none());

        let cal_body = br#"{"jsonrpc":"2.0","id":3,"method":"resources/read","params":{"uri":"nanikaai://calendar"}}"#;
        let McpHttpOutcome::Json(cal_resp) = handle_mcp_json_body(&b, cal_body) else {
            panic!("expected calendar json");
        };
        let cal_text = cal_resp["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(!cal_text.contains("ics_urls"));
        assert!(!cal_text.contains("private-token"));
    }

    #[test]
    fn blocks_secrets_in_memo_and_sensitive_paths_in_narrate() {
        let b = MockBackend::new();
        let synthetic_secret = format!("my {}=sample-value", ["api", "_key"].concat());
        let bad_memo = json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "nanikaai_memo_add",
                "arguments": { "text": synthetic_secret }
            }
        });
        let McpHttpOutcome::Json(resp) =
            handle_mcp_json_body(&b, serde_json::to_vec(&bad_memo).unwrap().as_slice())
        else {
            panic!("expected json");
        };
        assert_eq!(resp["result"]["isError"], true);

        let bad_narrate = json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "nanikaai_narrate",
                "arguments": { "path": "/tmp/.env" }
            }
        });
        let McpHttpOutcome::Json(n_resp) =
            handle_mcp_json_body(&b, serde_json::to_vec(&bad_narrate).unwrap().as_slice())
        else {
            panic!("expected json");
        };
        assert_eq!(n_resp["result"]["isError"], true);
    }

    #[test]
    fn rejects_oversized_body_and_invalid_json() {
        let b = MockBackend::new();
        let huge = vec![b' '; MAX_MCP_BODY_BYTES + 1];
        assert!(matches!(
            handle_mcp_json_body(&b, &huge),
            McpHttpOutcome::PayloadTooLarge(_)
        ));
        let McpHttpOutcome::Json(bad) = handle_mcp_json_body(&b, b"{not json") else {
            panic!("expected json error");
        };
        assert_eq!(bad["error"]["code"], -32700);

        let bad_id = br#"{"jsonrpc":"2.0","id":{"nested":1},"method":"ping"}"#;
        let McpHttpOutcome::Json(bad_id_resp) = handle_mcp_json_body(&b, bad_id) else {
            panic!("expected invalid request error");
        };
        assert_eq!(bad_id_resp["error"]["code"], -32600);

        let bad_preset = json!({
            "jsonrpc": "2.0",
            "id": 22,
            "method": "tools/call",
            "params": {
                "name": "nanikaai_narrate",
                "arguments": { "text": "Hello", "preset": "unknown_voice", "dry_run": true }
            }
        });
        let McpHttpOutcome::Json(preset_resp) =
            handle_mcp_json_body(&b, serde_json::to_vec(&bad_preset).unwrap().as_slice())
        else {
            panic!("expected preset tool error");
        };
        assert_eq!(preset_resp["result"]["isError"], true);

        let cleaned = format_plain_text_as_sakura_script("Hi\x07\x00\tthere\nline2", None, None);
        assert!(!cleaned.contains('\x07') && !cleaned.contains('\x00'));
        assert!(cleaned.contains("Hi there\\nline2"));
    }
}
