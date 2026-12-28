//! 透明な長期記憶・関心事保管ボックス（Inspectable Persistent Memory & Interest Vault / `SPEC-AI-11`）。
//!
//! 100% Safe Rust・完全オフライン対応。
//! `ConfigStore` にシェル（ゴースト）別で永続化されている長期記憶（`MemoryItem`）および
//! 会話関心事（`interests`）を、ユーザーがいつでも一覧・検索・追加/更新・個別削除・
//! 関心事管理・全消去・Markdown 出力できる透明な管理層を提供する。
//!
//! - シークレット（API キー・トークン・秘密鍵）の記憶/関心事への保存を事前遮断する。
//! - 読み出し・プレビュー・Markdown 出力・MCP 応答では常に `redact_agent_secrets` を適用する。
//! - 無スクロール 2 ページ吹出しハブ（`\q` タグ間改行ゼロ・`U+2715` 禁止）を生成する。

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::agent_secretary::redact_agent_secrets;
use crate::config_store::{
    ConfigStore, MemoryItem, MAX_INTEREST_TOPICS, MAX_MEMORIES_PER_SHELL,
};
use crate::i18n::UiLang;
use crate::morning_briefing::escape_sakura_plain;

/// タイトル最大文字数。
pub const MAX_MEMORY_TITLE_CHARS: usize = 120;
/// 本文最大文字数。
pub const MAX_MEMORY_CONTENT_CHARS: usize = 4_000;

/// 読み出し・表示用の 1 件の記憶エントリ（シークレット自動マスク済み）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryVaultItem {
    pub index: usize,
    pub title: String,
    pub content: String,
    pub preview: String,
    pub updated_at: String,
    pub redacted: bool,
}

/// シェル単位の記憶・関心事スナップショット。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryVaultSnapshot {
    pub shell_id: String,
    pub memory_count: usize,
    pub max_memories: usize,
    pub interest_count: usize,
    pub max_interests: usize,
    pub query: String,
    pub memories: Vec<MemoryVaultItem>,
    pub interests: Vec<String>,
    pub storage_file: String,
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let out: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{out}…")
    } else {
        out
    }
}

fn collapse_single_line(raw: &str, max_chars: usize) -> String {
    let compact: String = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    truncate_chars(&compact, max_chars)
}

/// 入力に API キー・トークン・秘密鍵等の機密情報が含まれるかを判定する。
pub fn contains_blocked_secret(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    if redact_agent_secrets(trimmed) != trimmed {
        return true;
    }
    let upper = trimmed.to_ascii_uppercase();
    upper.contains("BEGIN PRIVATE KEY")
        || upper.contains("BEGIN RSA PRIVATE KEY")
        || upper.contains("BEGIN OPENSSH PRIVATE KEY")
        || upper.contains("BEGIN EC PRIVATE KEY")
}

/// シェル ID を解決する（未指定または空ならアクティブシェル）。
pub fn resolve_target_shell(store: &ConfigStore, shell_id: Option<&str>) -> String {
    let requested = shell_id.unwrap_or("").trim();
    if !requested.is_empty() {
        return requested.chars().take(64).collect();
    }
    let active = store.get().active_shell_id;
    if active.trim().is_empty() {
        "neo_default".to_string()
    } else {
        active
    }
}

/// 指定シェルの記憶・関心事スナップショットを構築する（検索フィルタ・シークレット自動マスク付き）。
pub fn snapshot_for_shell(
    store: &ConfigStore,
    shell_id: Option<&str>,
    query: Option<&str>,
) -> MemoryVaultSnapshot {
    let target = resolve_target_shell(store, shell_id);
    let q = query.unwrap_or("").trim().to_string();
    let q_lower = q.to_lowercase();

    let raw_mems = store.list_memories_for_shell(&target);
    let total_mems = raw_mems.len();

    let mut items = Vec::new();
    for (idx, m) in raw_mems.iter().enumerate() {
        let safe_title = redact_agent_secrets(&m.title);
        let safe_content = redact_agent_secrets(&m.content);
        let redacted = safe_title != m.title || safe_content != m.content;
        if !q_lower.is_empty()
            && !safe_title.to_lowercase().contains(&q_lower)
            && !safe_content.to_lowercase().contains(&q_lower)
        {
            continue;
        }
        let preview = collapse_single_line(&safe_content, 96);
        items.push(MemoryVaultItem {
            index: idx,
            title: safe_title,
            content: safe_content,
            preview,
            updated_at: m.updated_at.clone(),
            redacted,
        });
    }
    // 新しい記憶が先頭に来るように逆順表示
    items.reverse();

    let interests: Vec<String> = store
        .interests_for_shell(&target)
        .into_iter()
        .map(|t| redact_agent_secrets(&t))
        .collect();

    MemoryVaultSnapshot {
        shell_id: target,
        memory_count: total_mems,
        max_memories: MAX_MEMORIES_PER_SHELL,
        interest_count: interests.len(),
        max_interests: MAX_INTEREST_TOPICS,
        query: q,
        memories: items,
        interests,
        storage_file: "config.json".to_string(),
    }
}

/// シークレット検査付きで長期記憶を追加/更新する。
pub fn upsert_memory_safe(
    store: &ConfigStore,
    shell_id: Option<&str>,
    title: &str,
    content: &str,
) -> Result<MemoryItem, String> {
    let clean_title = title.trim();
    let clean_content = content.trim();
    if clean_title.is_empty() {
        return Err("Memory title is required.".to_string());
    }
    if clean_content.is_empty() {
        return Err("Memory content is required.".to_string());
    }
    if clean_title.chars().count() > MAX_MEMORY_TITLE_CHARS {
        return Err(format!(
            "Memory title exceeds {MAX_MEMORY_TITLE_CHARS} characters."
        ));
    }
    if clean_content.chars().count() > MAX_MEMORY_CONTENT_CHARS {
        return Err(format!(
            "Memory content exceeds {MAX_MEMORY_CONTENT_CHARS} characters."
        ));
    }
    if contains_blocked_secret(clean_title) || contains_blocked_secret(clean_content) {
        return Err(
            "Blocked memory save: potential API key, token, or private key detected.".to_string(),
        );
    }
    let target = resolve_target_shell(store, shell_id);
    Ok(store.upsert_memory_for_shell(&target, clean_title, clean_content))
}

/// タイトル指定（大文字小文字無視）で長期記憶を 1 件削除する。
pub fn delete_memory_safe(
    store: &ConfigStore,
    shell_id: Option<&str>,
    title: &str,
) -> Result<bool, String> {
    let clean_title = title.trim();
    if clean_title.is_empty() {
        return Err("Memory title is required for deletion.".to_string());
    }
    let target = resolve_target_shell(store, shell_id);
    Ok(store.delete_memory_for_shell(&target, clean_title))
}

/// 最新の長期記憶を 1 件削除する（吹出しワンクリック操作用）。
pub fn delete_latest_memory_safe(
    store: &ConfigStore,
    shell_id: Option<&str>,
) -> Option<String> {
    let target = resolve_target_shell(store, shell_id);
    let latest_title = store
        .list_memories_for_shell(&target)
        .last()
        .map(|m| m.title.clone())?;
    if store.delete_memory_for_shell(&target, &latest_title) {
        Some(redact_agent_secrets(&latest_title))
    } else {
        None
    }
}

/// 指定シェルの長期記憶を全消去する。
pub fn clear_memories_safe(store: &ConfigStore, shell_id: Option<&str>) -> usize {
    let target = resolve_target_shell(store, shell_id);
    store.clear_memories_for_shell(&target)
}

/// シークレット検査付きで会話関心事を追加する。
pub fn add_interest_safe(
    store: &ConfigStore,
    shell_id: Option<&str>,
    topic: &str,
) -> Result<Vec<String>, String> {
    let clean = topic.trim();
    if clean.is_empty() {
        return Err("Interest topic is required.".to_string());
    }
    if contains_blocked_secret(clean) {
        return Err(
            "Blocked interest save: potential API key, token, or private key detected.".to_string(),
        );
    }
    let target = resolve_target_shell(store, shell_id);
    Ok(store.add_interests_for_shell(&target, &[clean.to_string()]))
}

/// 会話関心事を 1 件削除する。
pub fn remove_interest_safe(
    store: &ConfigStore,
    shell_id: Option<&str>,
    topic: &str,
) -> Result<Vec<String>, String> {
    let clean = topic.trim();
    if clean.is_empty() {
        return Err("Interest topic is required for removal.".to_string());
    }
    let target = resolve_target_shell(store, shell_id);
    Ok(store.remove_interest_for_shell(&target, clean))
}

/// 指定シェルの会話関心事を全消去する。
pub fn clear_interests_safe(store: &ConfigStore, shell_id: Option<&str>) -> usize {
    let target = resolve_target_shell(store, shell_id);
    store.clear_interests_for_shell(&target)
}

/// 記憶・関心事スナップショットを GFM Markdown レポートへ整形する（シークレット保護済み）。
pub fn export_vault_markdown(snap: &MemoryVaultSnapshot, lang: UiLang) -> String {
    let mut out = String::with_capacity(512);
    match lang {
        UiLang::Ko => {
            out.push_str(&format!(
                "# NanikaAi 장기 기억 · 관심사 보관함 (`{}`)\n\n",
                snap.shell_id
            ));
            out.push_str(&format!(
                "- 장기 기억: **{} / {}건** · 대화 관심사: **{} / {}건**\n\n",
                snap.memory_count, snap.max_memories, snap.interest_count, snap.max_interests
            ));
            out.push_str("## 장기 기억 목록\n\n");
            if snap.memories.is_empty() {
                out.push_str("_저장된 장기 기억이 없습니다._\n\n");
            } else {
                out.push_str("| 제목 | 내용 | 갱신 시각 |\n| :--- | :--- | :--- |\n");
                for m in &snap.memories {
                    let t = m.title.replace('|', "\\|").replace('\n', " ");
                    let c = m.content.replace('|', "\\|").replace('\n', " ");
                    out.push_str(&format!("| {t} | {c} | {} |\n", m.updated_at));
                }
                out.push('\n');
            }
            out.push_str("## 대화 관심사\n\n");
            if snap.interests.is_empty() {
                out.push_str("_등록된 관심사가 없습니다._\n");
            } else {
                for topic in &snap.interests {
                    out.push_str(&format!("- {topic}\n"));
                }
            }
        }
        UiLang::Ja => {
            out.push_str(&format!(
                "# NanikaAi 長期記憶・関心事ボックス (`{}`)\n\n",
                snap.shell_id
            ));
            out.push_str(&format!(
                "- 長期記憶: **{} / {}件** ・ 会話関心事: **{} / {}件**\n\n",
                snap.memory_count, snap.max_memories, snap.interest_count, snap.max_interests
            ));
            out.push_str("## 長期記憶一覧\n\n");
            if snap.memories.is_empty() {
                out.push_str("_保存された長期記憶はありません。_\n\n");
            } else {
                out.push_str("| タイトル | 内容 | 更新日時 |\n| :--- | :--- | :--- |\n");
                for m in &snap.memories {
                    let t = m.title.replace('|', "\\|").replace('\n', " ");
                    let c = m.content.replace('|', "\\|").replace('\n', " ");
                    out.push_str(&format!("| {t} | {c} | {} |\n", m.updated_at));
                }
                out.push('\n');
            }
            out.push_str("## 会話関心事\n\n");
            if snap.interests.is_empty() {
                out.push_str("_登録された関心事はありません。_\n");
            } else {
                for topic in &snap.interests {
                    out.push_str(&format!("- {topic}\n"));
                }
            }
        }
        UiLang::En => {
            out.push_str(&format!(
                "# NanikaAi Persistent Memory & Interest Vault (`{}`)\n\n",
                snap.shell_id
            ));
            out.push_str(&format!(
                "- Memories: **{} / {}** · Conversation Interests: **{} / {}**\n\n",
                snap.memory_count, snap.max_memories, snap.interest_count, snap.max_interests
            ));
            out.push_str("## Persistent Memories\n\n");
            if snap.memories.is_empty() {
                out.push_str("_No persistent memories saved yet._\n\n");
            } else {
                out.push_str("| Title | Content | Updated |\n| :--- | :--- | :--- |\n");
                for m in &snap.memories {
                    let t = m.title.replace('|', "\\|").replace('\n', " ");
                    let c = m.content.replace('|', "\\|").replace('\n', " ");
                    out.push_str(&format!("| {t} | {c} | {} |\n", m.updated_at));
                }
                out.push('\n');
            }
            out.push_str("## Conversation Interests\n\n");
            if snap.interests.is_empty() {
                out.push_str("_No conversation interests saved yet._\n");
            } else {
                for topic in &snap.interests {
                    out.push_str(&format!("- {topic}\n"));
                }
            }
        }
    }
    redact_agent_secrets(&out)
}

/// HTTP `GET /api/memory`・MCP `nanikaai://memory` 向けのシークレット保護済み JSON を生成する。
pub fn vault_status_json(
    store: &ConfigStore,
    shell_id: Option<&str>,
    query: Option<&str>,
    lang: UiLang,
) -> Value {
    let snap = snapshot_for_shell(store, shell_id, query);
    let matched_count = snap.memories.len();
    let redacted_count = snap.memories.iter().filter(|m| m.redacted).count();
    let items: Vec<Value> = snap
        .memories
        .iter()
        .map(|m| {
            json!({
                "index": m.index,
                "title": m.title,
                "content": m.content,
                "preview": m.preview,
                "updated_at": m.updated_at,
                "redacted": m.redacted,
            })
        })
        .collect();
    json!({
        "shell_id": snap.shell_id,
        "memory_count": snap.memory_count,
        "matched_count": matched_count,
        "max_memories": snap.max_memories,
        "interest_count": snap.interest_count,
        "max_interests": snap.max_interests,
        "redacted_count": redacted_count,
        "query": snap.query,
        "memories": items,
        "interests": snap.interests,
        "storage_file": snap.storage_file,
        "lang": match lang {
            UiLang::Ja => "ja",
            UiLang::Ko => "ko",
            UiLang::En => "en",
        },
        "secret_guard": true,
    })
}

/// 無スクロール・コンパクト 2 ページ吹出しハブ Sakura Script を生成する（`SPEC-AI-11`）。
///
/// 重要規約:
/// - `\q[...]` 選択肢タグの間に `\n` を入れない（縦溢れ・タイトル押し出し防止）。
/// - `U+2715` (`✕`) を絶対に使わない（`cosmic-text` 文字化け防止、`×` または絵文字を使用）。
pub fn build_memory_hub_script_from_snapshot(
    snap: &MemoryVaultSnapshot,
    page: usize,
    lang: UiLang,
) -> String {
    let shell_esc = escape_sakura_plain(&truncate_chars(&snap.shell_id, 11));
    let m_cnt = snap.memory_count;
    let i_cnt = snap.interest_count;

    let mut out = String::with_capacity(512);
    out.push_str("\\_q\\0\\s[5]");
    if page == 0 {
        match lang {
            UiLang::Ko => {
                out.push_str(&format!(
                    "🧠 기억 보관함 ({shell_esc} · 기억 {m_cnt} · 관심 {i_cnt})\\n"
                ));
                if snap.memories.is_empty() {
                    out.push_str("• 저장된 기억 없음 (대화 중 자동·수동 저장)\\n");
                    out.push_str("• 추가: /memory add 제목 :: 내용");
                } else {
                    for (idx, item) in snap.memories.iter().take(2).enumerate() {
                        let t = escape_sakura_plain(&truncate_chars(&item.title, 10));
                        let p = escape_sakura_plain(&truncate_chars(&item.preview, 15));
                        if idx == 0 && snap.memories.len() > 1 {
                            out.push_str(&format!("• [{t}] {p}\\n"));
                        } else if idx == 0 {
                            out.push_str(&format!("• [{t}] {p}\\n• /memory add 제목 :: 내용"));
                        } else {
                            out.push_str(&format!("• [{t}] {p}"));
                        }
                    }
                }
                let third_btn = if m_cnt > 0 {
                    "\\q[🧹 기억 비우기,__memory_confirm_clear__]"
                } else {
                    "\\q[✨ 프롬프트 허브,__prompt_hub__]"
                };
                out.push_str(&format!(
                    "\\q[🏷 관심사 ({i_cnt}),__memory_hub_interests__]\\q[📋 MD 복사,__memory_export_md__]{third_btn}"
                ));
            }
            UiLang::Ja => {
                out.push_str(&format!(
                    "🧠 記憶ボックス ({shell_esc}・記憶 {m_cnt}・関心 {i_cnt})\\n"
                ));
                if snap.memories.is_empty() {
                    out.push_str("• 保存された長期記憶はまだないよ\\n");
                    out.push_str("• 追加: /memory add 題名 :: 内容");
                } else {
                    for (idx, item) in snap.memories.iter().take(2).enumerate() {
                        let t = escape_sakura_plain(&truncate_chars(&item.title, 10));
                        let p = escape_sakura_plain(&truncate_chars(&item.preview, 14));
                        if idx == 0 && snap.memories.len() > 1 {
                            out.push_str(&format!("• [{t}] {p}\\n"));
                        } else if idx == 0 {
                            out.push_str(&format!("• [{t}] {p}\\n• /memory add 題名 :: 内容"));
                        } else {
                            out.push_str(&format!("• [{t}] {p}"));
                        }
                    }
                }
                let third_btn = if m_cnt > 0 {
                    "\\q[🧹 記憶クリア,__memory_confirm_clear__]"
                } else {
                    "\\q[✨ プロンプト,__prompt_hub__]"
                };
                out.push_str(&format!(
                    "\\q[🏷 関心事 ({i_cnt}),__memory_hub_interests__]\\q[📋 MD複製,__memory_export_md__]{third_btn}"
                ));
            }
            UiLang::En => {
                out.push_str(&format!(
                    "🧠 Memory Vault ({shell_esc} · {m_cnt} mem · {i_cnt} tags)\\n"
                ));
                if snap.memories.is_empty() {
                    out.push_str("• No saved memories yet\\n");
                    out.push_str("• Add: /memory add <title> :: <text>");
                } else {
                    for (idx, item) in snap.memories.iter().take(2).enumerate() {
                        let t = escape_sakura_plain(&truncate_chars(&item.title, 11));
                        let p = escape_sakura_plain(&truncate_chars(&item.preview, 18));
                        if idx == 0 && snap.memories.len() > 1 {
                            out.push_str(&format!("• [{t}] {p}\\n"));
                        } else if idx == 0 {
                            out.push_str(&format!("• [{t}] {p}\\n• /memory add <title> :: <text>"));
                        } else {
                            out.push_str(&format!("• [{t}] {p}"));
                        }
                    }
                }
                let third_btn = if m_cnt > 0 {
                    "\\q[🧹 Clear All,__memory_confirm_clear__]"
                } else {
                    "\\q[✨ Prompt Hub,__prompt_hub__]"
                };
                out.push_str(&format!(
                    "\\q[🏷 Interests ({i_cnt}),__memory_hub_interests__]\\q[📋 Copy MD,__memory_export_md__]{third_btn}"
                ));
            }
        }
    } else {
        let tags_line = if snap.interests.is_empty() {
            match lang {
                UiLang::Ko => "등록된 대화 관심사 없음".to_string(),
                UiLang::Ja => "登録された会話関心事なし".to_string(),
                UiLang::En => "No interests registered".to_string(),
            }
        } else {
            let joined = snap
                .interests
                .iter()
                .take(4)
                .map(|t| escape_sakura_plain(&truncate_chars(t, 12)))
                .collect::<Vec<_>>()
                .join(" · ");
            truncate_chars(&joined, 26)
        };
        match lang {
            UiLang::Ko => {
                out.push_str(&format!(
                    "🏷 관심사 보관함 (2/2 · 관심 {i_cnt} · 기억 {m_cnt})\\n"
                ));
                out.push_str(&format!("• {tags_line}\\n"));
                out.push_str("• 관리: /memory interest add <주제>");
                let third_btn = if m_cnt > 0 {
                    "\\q[🗑 최근 1건 삭제,__memory_del_latest__]"
                } else {
                    "\\q[⚡ 명령 팔레트,__slash_cmd_help__]"
                };
                out.push_str(&format!(
                    "\\q[◀ 기억 목록 ({m_cnt}),__memory_hub__]\\q[📋 MD 복사,__memory_export_md__]{third_btn}"
                ));
            }
            UiLang::Ja => {
                out.push_str(&format!(
                    "🏷 関心事ボックス (2/2・関心 {i_cnt}・記憶 {m_cnt})\\n"
                ));
                out.push_str(&format!("• {tags_line}\\n"));
                out.push_str("• 管理: /memory interest add <語句>");
                let third_btn = if m_cnt > 0 {
                    "\\q[🗑 最新1件削除,__memory_del_latest__]"
                } else {
                    "\\q[⚡ コマンド一覧,__slash_cmd_help__]"
                };
                out.push_str(&format!(
                    "\\q[◀ 記憶一覧 ({m_cnt}),__memory_hub__]\\q[📋 MD複製,__memory_export_md__]{third_btn}"
                ));
            }
            UiLang::En => {
                out.push_str(&format!(
                    "🏷 Interests (2/2 · {i_cnt} tags · {m_cnt} mem)\\n"
                ));
                out.push_str(&format!("• {tags_line}\\n"));
                out.push_str("• Edit: /memory interest add <topic>");
                let third_btn = if m_cnt > 0 {
                    "\\q[🗑 Delete Latest,__memory_del_latest__]"
                } else {
                    "\\q[⚡ Slash Palette,__slash_cmd_help__]"
                };
                out.push_str(&format!(
                    "\\q[◀ Memories ({m_cnt}),__memory_hub__]\\q[📋 Copy MD,__memory_export_md__]{third_btn}"
                ));
            }
        }
    }
    out.push_str("\\_q\\e");
    out
}

pub fn build_memory_hub_script(
    store: &ConfigStore,
    shell_id: Option<&str>,
    page: usize,
    lang: UiLang,
) -> String {
    let snap = snapshot_for_shell(store, shell_id, None);
    build_memory_hub_script_from_snapshot(&snap, page, lang)
}

/// 誤削除防止の 2 段階クリア確認吹出しを生成する。
pub fn build_memory_clear_confirm_script(
    shell_id: &str,
    count: usize,
    lang: UiLang,
) -> String {
    let shell_esc = escape_sakura_plain(&truncate_chars(shell_id, 18));
    match lang {
        UiLang::Ko => format!(
            "\\_q\\0\\s[3]⚠️ `{shell_esc}`의 장기 기억 {count}건을 모두 삭제할까요?\\n• 삭제한 기억은 되돌릴 수 없어요 (먼저 Markdown 복사를 권장).\\q[🗑 전체 삭제 확정,__memory_do_clear__]\\q[↩ 취소하고 돌아가기,__memory_hub__]\\_q\\e"
        ),
        UiLang::Ja => format!(
            "\\_q\\0\\s[3]⚠️ `{shell_esc}` の長期記憶 {count}件をすべて消去してもいい？\\n• 消去後は元に戻せないよ（先に Markdown 複製がおすすめ）。\\q[🗑 全消去を確定,__memory_do_clear__]\\q[↩ キャンセルして戻る,__memory_hub__]\\_q\\e"
        ),
        UiLang::En => format!(
            "\\_q\\0\\s[3]⚠️ Clear all {count} persistent memories for `{shell_esc}`?\\n• This cannot be undone (export Markdown first if needed).\\q[🗑 Confirm Clear All,__memory_do_clear__]\\q[↩ Cancel & Back,__memory_hub__]\\_q\\e"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_store(name: &str) -> (PathBuf, ConfigStore) {
        let dir = std::env::temp_dir().join(format!(
            "nanikaai_memvault_test_{}_{}",
            name,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = ConfigStore::new(Some(dir.clone()));
        (dir, store)
    }

    #[test]
    fn memory_vault_crud_shell_isolation_and_secret_blocking() {
        let (dir, store) = temp_store("crud");

        // Secret inputs must be blocked before persistence
        let fake_gh = ["ghp", "_1234567890abcdefghijklmnopqrstuvwx"].concat();
        assert!(upsert_memory_safe(&store, Some("neo_default"), "Token", &fake_gh).is_err());
        assert!(add_interest_safe(&store, Some("neo_default"), &fake_gh).is_err());
        assert!(upsert_memory_safe(&store, Some("neo_default"), "", "hello").is_err());
        assert!(upsert_memory_safe(&store, Some("neo_default"), "Title", "   ").is_err());

        // Safe upsert + per-shell isolation
        upsert_memory_safe(
            &store,
            Some("neo_default"),
            "선호 언어",
            "한국어와 Rust를 가장 선호함",
        )
        .unwrap();
        upsert_memory_safe(
            &store,
            Some("neo_default"),
            "아침 루틴",
            "매일 08:30 브리핑과 드립 커피",
        )
        .unwrap();
        upsert_memory_safe(&store, Some("mayura"), "Other Shell", "Isolated memory").unwrap();

        add_interest_safe(&store, Some("neo_default"), "Rust").unwrap();
        add_interest_safe(&store, Some("neo_default"), "로컬 AI").unwrap();

        let snap = snapshot_for_shell(&store, Some("neo_default"), None);
        assert_eq!(snap.memory_count, 2);
        assert_eq!(snap.interest_count, 2);
        assert!(snap.memories.iter().all(|m| m.title != "Other Shell"));

        // Search filter
        let filtered = snapshot_for_shell(&store, Some("neo_default"), Some("커피"));
        assert_eq!(filtered.memories.len(), 1);
        assert_eq!(filtered.memories[0].title, "아침 루틴");

        // Delete 1 memory
        assert!(delete_memory_safe(&store, Some("neo_default"), "아침 루틴").unwrap());
        assert!(!delete_memory_safe(&store, Some("neo_default"), "없는 항목").unwrap());
        assert_eq!(
            snapshot_for_shell(&store, Some("neo_default"), None).memory_count,
            1
        );

        // Remove interest + clear
        let after_rm = remove_interest_safe(&store, Some("neo_default"), "Rust").unwrap();
        assert_eq!(after_rm, vec!["로컬 AI".to_string()]);
        assert_eq!(clear_memories_safe(&store, Some("neo_default")), 1);
        assert_eq!(
            snapshot_for_shell(&store, Some("mayura"), None).memory_count,
            1
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn memory_vault_redacts_legacy_secrets_and_builds_zero_scroll_hub() {
        let (dir, store) = temp_store("hub");
        let fake_sk = ["sk", "-1234567890abcdefghijklmnop"].concat();
        // Simulate a legacy entry written directly to ConfigStore
        store.upsert_memory_for_shell("neo_default", "LegacyNote", &format!("key={fake_sk}"));
        store.add_interests_for_shell("neo_default", &["MCP".to_string(), "Live2D".to_string()]);

        let snap = snapshot_for_shell(&store, Some("neo_default"), None);
        assert_eq!(snap.memories.len(), 1);
        assert!(snap.memories[0].redacted);
        assert!(!snap.memories[0].content.contains(&fake_sk));
        assert!(snap.memories[0].content.contains("[REDACTED]"));

        let md = export_vault_markdown(&snap, UiLang::Ko);
        assert!(md.contains("[REDACTED]"));
        assert!(!md.contains(&fake_sk));
        assert!(md.contains("Live2D"));

        // Verify zero-scroll invariants across all languages and both pages
        for lang in [UiLang::Ko, UiLang::Ja, UiLang::En] {
            for page in [0usize, 1] {
                let script = build_memory_hub_script_from_snapshot(&snap, page, lang);
                assert!(script.starts_with("\\_q"));
                assert!(script.ends_with("\\_q\\e"));
                assert!(!script.contains('\u{2715}'), "U+2715 forbidden");
                assert!(!script.contains("]\\n\\q["), "newline between \\q tags forbidden");
                assert!(!script.contains(&fake_sk));
            }
            let confirm = build_memory_clear_confirm_script("neo_default", 2, lang);
            assert!(!confirm.contains('\u{2715}'));
            assert!(!confirm.contains("]\\n\\q["));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
