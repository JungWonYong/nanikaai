# NanikaAi — HTTP / SSTP API Reference

> 🏠 **[README (JA)](../README.md)** · **[README (EN)](../README.en.md)** · **[README (KO)](../README.ko.md)** · 📋 **[BEHAVIOR_SPEC.md](BEHAVIOR_SPEC.md)**

NanikaAi exposes a local **HTTP JSON API** (`127.0.0.1:9821`) and a classic **SSTP/1.4 TCP server** (`127.0.0.1:9801`) simultaneously.

| Action | Endpoint / Protocol | Example Payload / Command |
| :--- | :--- | :--- |
| Health check | `GET http://127.0.0.1:9821/api/health` | `curl -s http://127.0.0.1:9821/api/health` |
| AI chat | `POST http://127.0.0.1:9821/api/chat` | `{"message": "Hello!"}` |
| Speak Sakura Script | `POST http://127.0.0.1:9821/api/speak` | `{"script": "\\0\\s[5]Hello!\\1\\s[10]Nice to meet you!\\e"}` |
| Switch skin | `POST http://127.0.0.1:9821/api/skin` | `{"shell": "neo_default", "balloon": "clean_default"}` |
| Switch AI provider | `POST http://127.0.0.1:9821/api/provider` | `{"provider": "ollama", "model": "auto"}` |
| Voices / TTS | `GET /api/voices` · `POST /api/voice` | `{"tts_engine": "auto", "kero_voice_archetype": "boy"}` |
| Emotional Narration & Bookmarks | `GET/POST /api/narrate` · `POST /api/narrate/kindle` · `POST /api/narrate/stop` | `{"path": "/path/to/novel.epub", "resume": true}` · `{"action": "pause"}` · `{"action": "resume"}` · `{"action": "next"}` · `{"action": "prev"}` · `{"action": "bookmarks"}` · `{"action": "clear_bookmark"}` |
| Task Diary (Open Book) | `GET/POST /api/diary` | `{"action": "plan", "title": "Routine", "tasks": ["Step 1", "Step 2"]}` · `{"action": "update", "task_index": 1, "status": "done", "result": "OK"}` · `{"action": "history"}` · `{"action": "select_history", "history_index": 1}` · `{"action": "select_task", "task_index": 1}` · `{"action": "export_markdown"}` · `{"action": "resize", "width": 920, "height": 600}` |
| Local Knowledge RAG (Offline) | `GET/POST /api/knowledge` | `{"action": "add_folder", "folder": "~/Notes"}` · `{"action": "search", "query": "design notes", "top_k": 5}` · `{"action": "reindex"}` |
| Pomodoro & Focus Streak | `GET/POST /api/focus` | `{"action": "start", "preset_idx": 0}` · `{"action": "record_session", "minutes": 25, "label": "Deep work"}` · `{"action": "report"}` · `{"action": "skip"}` |
| Quick Brain-Dump Capture | `POST /api/capture` | `{"text": "# Sprint\n- [ ] Fix bug\nメモ: 次回案", "target": "auto", "dry_run": false}` |
| Ambient Morning Briefing | `GET/POST /api/briefing` | `{"action": "preview" \| "speak" \| "export_markdown", "lang": "auto" \| "ja" \| "ko" \| "en"}` |
| Procedural Ambient Soundscape | `GET/POST /api/ambient` | `{"action": "start" \| "stop" \| "toggle" \| "configure", "preset": "rain" \| "fireplace" \| "brown_noise" \| "lofi_drone", "volume": 0.35, "sync_pomodoro": false}` |
| Companion Bond Level & Mini-Games | `GET/POST /api/bond` | `{"action": "status" \| "pet" \| "treat" \| "rps" \| "quiz_next" \| "quiz_answer" \| "reset", "choice": "rock" \| "scissors" \| "paper", "quiz_id": 0, "choice_idx": 1}` |
| Offline Slash Commands | `GET/POST /api/commands` | `{"command": "/help" \| "/budget work" \| "/plan morning" \| "/inbox" \| "/workspace" \| "/memory" \| "/prompt" \| "/policy" \| "/models" \| "/do morning_prep" \| "/routine on" \| "/organize downloads" \| "/mcp hub" \| "/pomo start" \| "/ambient rain" \| "/memo Buy milk" \| "/wellness now", "dry_run": false}` |
| 20-20-20 Micro-Wellness Companion | `GET/POST /api/wellness` | `{"action": "status" \| "configure" \| "toggle" \| "nudge" \| "complete" \| "snooze", "kind": "eye_rest" \| "hydrate" \| "stretch", "enabled": true, "interval_min": 20}` |
| AI Secretary Chalkboard, History & Approval Risk Preview | `GET/POST /api/agent` | `{"action": "preset" \| "start" \| "update_step" \| "request_approval" \| "inspect_approval" \| "approve" \| "approve_always" \| "reject" \| "cancel" \| "history" \| "select_history" \| "step_history" \| "clear_history" \| "open_board" \| "close_board" \| "engineer_mode", "preset": "morning_prep" \| "clipboard_triage" \| "knowledge_audit" \| "daily_wrapup", "preview_lines": ["~ a.pdf -> Docs/a.pdf"], "reversible": true, "history_index": 0, "delta": 1}` |
| Scheduled AI Secretary Routines | `GET/POST /api/routines` | `{"action": "status" \| "hub" \| "configure" \| "toggle_master" \| "toggle" \| "run_now" \| "add_custom" \| "remove_custom" \| "reset_defaults", "id": "morning_routine", "time": "08:30", "cadence": "daily" \| "weekdays" \| "weekly_fri", "enabled": true}` |
| Local Folder & Doc Organizer | `GET/POST /api/organize` | `{"action": "status" \| "hub" \| "history" \| "dry_run" \| "apply" \| "undo" \| "cancel_plan", "path": "downloads" \| "desktop" \| "<safe_dir>", "mode": "category" \| "date_month"}` |
| External Local MCP Client Hub | `GET/POST /api/mcp-hub` | `{"action": "status" \| "hub" \| "add_server" \| "remove_server" \| "toggle_server" \| "discover" \| "discover_all" \| "allow_tool" \| "deny_tool" \| "call_tool" \| "approve" \| "cancel", "server_id": "local-notes", "url": "http://127.0.0.1:9900/mcp", "tool_name": "list_notes", "arguments": {}}` |
| Local AI Hardware Fit & Model Advisor | `GET/POST /api/models/advisor` | `{"action": "status" \| "hub" \| "apply" \| "preset", "model": "gemma4:e4b", "ram_gb": 48.0, "cpu_cores": 14, "lang": "ko", "speak": false}` |
| Sentinel Security Policy & Audit Log | `GET/POST /api/agent/security` | `{"action": "status" \| "hub" \| "board" \| "toggle_board" \| "revoke" \| "clear_policies" \| "clear_audit" \| "export_markdown", "action_key": "clipboard_triage_apply", "decision": "approved", "limit": 20, "lang": "ko"}` |
| Reusable Prompt Templates & Workflow Macros | `GET/POST /api/prompts` | `{"action": "list" \| "hub" \| "render" \| "run" \| "upsert" \| "delete" \| "reset_custom", "id": "summarize", "input": "Notes...", "clipboard": "", "lang": "ko"}` |
| Inspectable Persistent Memory & Interest Vault | `GET/POST /api/memory` | `GET /api/memory?q=Rust` · `{"action": "list" \| "hub" \| "search" \| "upsert" \| "delete" \| "clear" \| "add_interest" \| "remove_interest" \| "clear_interests" \| "export_markdown", "title": "Style", "content": "Prefer concise Korean", "lang": "ko"}` |
| Local Workspace Context Anchors | `GET/POST /api/workspace` | `GET /api/workspace` · `{"action": "list" \| "hub" \| "active" \| "pin" \| "select" \| "note" \| "unpin" \| "scan" \| "clear" \| "export_markdown", "path": "~/Projects/demo", "name": "Demo", "note": "Safe Rust focus", "lang": "ko"}` |
| Delegation Notification Inbox & Unread Digest | `GET/POST /api/inbox` | `GET /api/inbox?filter=unread` · `{"action": "list" \| "hub" \| "digest" \| "push" \| "mark_read" \| "mark_all_read" \| "toggle_pin" \| "dismiss" \| "clear_read" \| "clear_all" \| "open_chalkboard", "source": "routine" \| "mission" \| "organizer" \| "mcp" \| "system", "severity": "pending_approval" \| "completed" \| "error" \| "info", "title": "Downloads dry-run", "summary": "12 files staged", "lang": "ko"}` |
| Chalkboard Preflight Plan Editor | `GET/POST /api/agent/plan` | `GET /api/agent/plan` · `{"action": "status" \| "hub" \| "presets" \| "stage" \| "toggle_step" \| "set_step" \| "set_steps" \| "select_all" \| "add_step" \| "remove_step" \| "run" \| "cancel" \| "open_chalkboard", "preset": "morning_prep" \| "clipboard_triage" \| "knowledge_audit" \| "daily_wrapup", "step_id": 2, "step_title": "Check inbox", "permission": "read_only" \| "write_local" \| "external_call", "lang": "ko"}` |
| Sentinel Autonomy Budget & Trust Lease | `GET/POST /api/sentinel/budget` | `GET /api/sentinel/budget` · `{"action": "status" \| "hub" \| "presets" \| "preset" \| "grant" \| "revoke" \| "check" \| "open_chalkboard", "preset": "quick_safe" \| "work_session" \| "deep_focus", "max_risk": "low" \| "medium", "duration_mins": 30, "max_ops": 10, "lang": "ko"}` |
| Settings / Backlog (Pin & Search) | `GET/POST /api/settings` · `GET/POST /api/backlog` | `GET /api/settings` (`modified_counts`) · `POST /api/settings {"reset_tab": "appearance" \| "os" \| "voice" \| "ai"}` · `GET /api/backlog?q=keyword&pinned_only=true` · `POST /api/backlog {"action": "pin_latest" \| "pin" \| "unpin" \| "search" \| "clear_pins"}` |
| List skins / providers | `GET /api/skins` · `GET /api/providers` | `curl -s http://127.0.0.1:9821/api/providers` |
| Local MCP Server (Streamable HTTP) | `GET http://127.0.0.1:9821/mcp` · `POST http://127.0.0.1:9821/mcp` | `{"jsonrpc":"2.0","id":1,"method":"tools/list"}` (`127.0.0.1` only, Origin CSRF guard, 33 tools, 26 `nanikaai://` resources including `nanikaai://sentinel/budget`, `nanikaai://agent/plan`, `nanikaai://inbox` & `nanikaai://agent/approval` & native `prompts/list` + `prompts/get`) |
| Classic TCP `SSTP/1.4` | `127.0.0.1:9801` | `SEND SSTP/1.4` (`Charset: UTF-8`, `Script: ...`) |

## Local MCP Server (`POST /mcp`)

NanikaAi exposes a loopback-only (`127.0.0.1`) **Model Context Protocol (MCP) Streamable HTTP** endpoint (`protocolVersion: 2025-03-26`) so external AI agents (Antigravity, Claude Code, Cursor, VS Code, etc.) can notify the desktop mascot, update the illustrated open-book Task Diary, add sticky memos, start/stop emotional narration, or read status/backlog/calendar resources without exposing secrets.

- **Discovery & ready-to-paste config**: `curl -s http://127.0.0.1:9821/mcp`
- **Client configuration snippet**:

```json
{
  "mcpServers": {
    "nanikaai": {
      "url": "http://127.0.0.1:9821/mcp"
    }
  }
}
```
