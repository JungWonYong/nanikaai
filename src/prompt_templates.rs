//! 再利用可能なプロンプトテンプレート＆ローカルワークフローマクロハブ（`SPEC-AI-10`）。
//!
//! 100% Safe Rust・完全オフライン対応。よく使う定型プロンプト 6 種を内蔵し、
//! ユーザー独自のカスタムテンプレートを `<config_dir>/prompt_templates.json` へ
//! 原子的書き込み（`.tmp` -> `rename`）で永続化する。
//! `{{input}}` / `{{clipboard}}` / `{{lang}}` 変数展開、シークレット自動マスクプレビュー、
//! 無スクロール吹出しハブ、HTTP `/api/prompts`、および MCP ネイティブ
//! `prompts/list`・`prompts/get` プロトコルを提供する。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::agent_secretary::redact_agent_secrets;
use crate::i18n::UiLang;
use crate::morning_briefing::escape_sakura_plain;

/// 永続化ファイル名（`<config_dir>/prompt_templates.json`）。
pub const PROMPT_TEMPLATES_FILENAME: &str = "prompt_templates.json";
/// ユーザーカスタムテンプレート最大保持件数。
pub const MAX_CUSTOM_TEMPLATES: usize = 64;
/// テンプレート本文最大文字数。
pub const MAX_TEMPLATE_BODY_CHARS: usize = 8_192;
/// 展開時入力テキスト最大文字数。
pub const MAX_INPUT_CHARS: usize = 12_000;

/// テンプレート引数のメタデータ（MCP `prompts/list` `arguments` 準拠）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptTemplateArg {
    pub name: String,
    pub description: String,
    pub required: bool,
}

/// 1 件のプロンプトテンプレート定義。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptTemplate {
    pub id: String,
    pub title_ja: String,
    pub title_ko: String,
    pub title_en: String,
    pub description_ja: String,
    pub description_ko: String,
    pub description_en: String,
    pub category: String,
    pub icon: String,
    pub body: String,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub use_count: u64,
    #[serde(default)]
    pub updated_at: String,
}

impl PromptTemplate {
    pub fn title(&self, lang: UiLang) -> &str {
        match lang {
            UiLang::Ja => &self.title_ja,
            UiLang::Ko => &self.title_ko,
            UiLang::En => &self.title_en,
        }
    }

    pub fn description(&self, lang: UiLang) -> &str {
        match lang {
            UiLang::Ja => &self.description_ja,
            UiLang::Ko => &self.description_ko,
            UiLang::En => &self.description_en,
        }
    }

    /// テンプレート本文に含まれる `{{var}}` プレースホルダを抽出し、MCP 引数仕様を生成する。
    pub fn extract_arguments(&self, lang: UiLang) -> Vec<PromptTemplateArg> {
        let mut seen = Vec::<String>::new();
        let bytes = self.body.as_bytes();
        let mut i = 0;
        while i + 4 <= bytes.len() {
            if bytes[i] == b'{' && bytes[i + 1] == b'{' {
                if let Some(rel_end) = self.body[i + 2..].find("}}") {
                    let raw_key = self.body[i + 2..i + 2 + rel_end].trim();
                    if !raw_key.is_empty()
                        && raw_key.len() <= 32
                        && raw_key
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                        && !seen.iter().any(|k| k == raw_key)
                    {
                        seen.push(raw_key.to_string());
                    }
                    i += 2 + rel_end + 2;
                    continue;
                }
            }
            i += 1;
        }
        seen.into_iter()
            .map(|name| {
                let (desc, required) = match name.as_str() {
                    "input" => (
                        match lang {
                            UiLang::Ja => "対象テキスト（空の場合はクリップボード内容を使用）",
                            UiLang::Ko => "대상 텍스트 (비어 있으면 클립보드 내용 사용)",
                            UiLang::En => "Target text (falls back to clipboard when omitted)",
                        }
                        .to_string(),
                        false,
                    ),
                    "clipboard" => (
                        match lang {
                            UiLang::Ja => "クリップボードから取得したテキスト",
                            UiLang::Ko => "클립보드에서 읽어온 텍스트",
                            UiLang::En => "Text captured from the local clipboard",
                        }
                        .to_string(),
                        false,
                    ),
                    "lang" => (
                        match lang {
                            UiLang::Ja => "出力言語（例: 日本語 / 한국어 / English）",
                            UiLang::Ko => "출력 언어 (예: 한국어 / 日本語 / English)",
                            UiLang::En => "Target language (e.g. English / Korean / Japanese)",
                        }
                        .to_string(),
                        false,
                    ),
                    other => (format!("Template variable '{other}'"), false),
                };
                PromptTemplateArg {
                    name,
                    description: desc,
                    required,
                }
            })
            .collect()
    }
}

/// 永続化データ構造。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PromptTemplateStore {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub custom_templates: Vec<PromptTemplate>,
    #[serde(default)]
    pub usage_counts: BTreeMap<String, u64>,
}

fn default_schema_version() -> u32 {
    1
}

/// カタログ一覧スナップショット。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PromptCatalogSnapshot {
    pub templates: Vec<PromptTemplate>,
    pub builtin_count: usize,
    pub custom_count: usize,
    pub total_count: usize,
    pub total_runs: u64,
    pub storage_file: String,
}

/// テンプレート展開結果。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RenderedPrompt {
    pub id: String,
    pub title: String,
    pub category: String,
    pub builtin: bool,
    pub prompt_text: String,
    pub redacted_preview: String,
    pub used_clipboard: bool,
    pub missing_vars: Vec<String>,
    pub use_count: u64,
}

/// 6 種の内蔵プロンプトプリセットを返す。
pub fn builtin_prompt_templates() -> Vec<PromptTemplate> {
    vec![
        PromptTemplate {
            id: "summarize".to_string(),
            title_ja: "3行要点まとめ".to_string(),
            title_ko: "3줄 핵심 요약".to_string(),
            title_en: "3-Bullet Summary".to_string(),
            description_ja: "長文やメモを3つの要点と次のアクションに簡潔要約".to_string(),
            description_ko: "긴 글이나 메모를 3가지 핵심 요점과 다음 행동으로 간결하게 요약".to_string(),
            description_en: "Distill long text into 3 key bullets and next action".to_string(),
            category: "writing".to_string(),
            icon: "📝".to_string(),
            body: "Summarize the following content into 3 concise bullet points and 1 recommended next action in {{lang}}:\n\n{{input}}".to_string(),
            builtin: true,
            use_count: 0,
            updated_at: "builtin".to_string(),
        },
        PromptTemplate {
            id: "translate".to_string(),
            title_ja: "自然な多言語翻訳".to_string(),
            title_ko: "자연스러운 다국어 번역".to_string(),
            title_en: "Natural Translation".to_string(),
            description_ja: "ニュアンスと専門用語を保って自然な表現へ翻訳".to_string(),
            description_ko: "뉘앙스와 전문 용어를 살려 자연스럽게 번역".to_string(),
            description_en: "Translate naturally while preserving tone and technical terms".to_string(),
            category: "translate".to_string(),
            icon: "🌐".to_string(),
            body: "Translate the following text into natural, idiomatic {{lang}} while preserving technical terms and formatting:\n\n{{input}}".to_string(),
            builtin: true,
            use_count: 0,
            updated_at: "builtin".to_string(),
        },
        PromptTemplate {
            id: "code_review".to_string(),
            title_ja: "コードレビュー（安全・性能）".to_string(),
            title_ko: "코드 리뷰 (안전·성능)".to_string(),
            title_en: "Code Review (Safety & Perf)".to_string(),
            description_ja: "バグ・セキュリティリスク・計算量改善点を優先度順に指摘".to_string(),
            description_ko: "버그·보안 위험·성능 개선 포인트를 우선순위 순으로 진단".to_string(),
            description_en: "Review code for bugs, security risks, and performance wins".to_string(),
            category: "dev".to_string(),
            icon: "🔎".to_string(),
            body: "Review the following code in {{lang}}. Prioritize: (1) correctness & edge-case bugs, (2) security / secret-handling issues, (3) concrete performance optimizations with minimal diff:\n\n{{input}}".to_string(),
            builtin: true,
            use_count: 0,
            updated_at: "builtin".to_string(),
        },
        PromptTemplate {
            id: "commit_msg".to_string(),
            title_ja: "コミットメッセージ作成".to_string(),
            title_ko: "커밋 메시지 작성".to_string(),
            title_en: "Conventional Commit".to_string(),
            description_ja: "差分から Conventional Commits 形式のタイトルと要点を生成".to_string(),
            description_ko: "변경 내용에서 Conventional Commits 제목과 핵심 본문 생성".to_string(),
            description_en: "Draft a Conventional Commit title and concise bullet body".to_string(),
            category: "dev".to_string(),
            icon: "🏷".to_string(),
            body: "Write a Conventional Commit message (feat/fix/perf/refactor/docs) with a 1-line summary (<=72 chars) and up to 4 concise bullet points in {{lang}} based on these changes:\n\n{{input}}".to_string(),
            builtin: true,
            use_count: 0,
            updated_at: "builtin".to_string(),
        },
        PromptTemplate {
            id: "polish_email".to_string(),
            title_ja: "丁寧なメール・連絡文整形".to_string(),
            title_ko: "정중한 메일·메시지 다듬기".to_string(),
            title_en: "Polish Email / Message".to_string(),
            description_ja: "下書きを簡潔で誤解のない丁寧なビジネス文面へ整える".to_string(),
            description_ko: "초안을 간결하고 오해 없는 정중한 비즈니스 문장으로 다듬기".to_string(),
            description_en: "Refine a rough draft into a polite, clear, concise message".to_string(),
            category: "writing".to_string(),
            icon: "✉".to_string(),
            body: "Rewrite the following draft in {{lang}} so it is polite, clear, and concise while preserving all facts and requests:\n\n{{input}}".to_string(),
            builtin: true,
            use_count: 0,
            updated_at: "builtin".to_string(),
        },
        PromptTemplate {
            id: "meeting_actions".to_string(),
            title_ja: "会議メモからアクション抽出".to_string(),
            title_ko: "회의 메모 액션아이템 추출".to_string(),
            title_en: "Extract Meeting Actions".to_string(),
            description_ja: "決定事項・担当者・期限・未決課題をチェックリスト化".to_string(),
            description_ko: "결정 사항·담당자·기한·미결 안건을 체크리스트로 정리".to_string(),
            description_en: "Extract decisions, owners, due dates, and open questions".to_string(),
            category: "meeting".to_string(),
            icon: "✅".to_string(),
            body: "Extract (1) Decisions, (2) Action Items with owner & deadline as `- [ ]` checkboxes, and (3) Open Questions in {{lang}} from these notes:\n\n{{input}}".to_string(),
            builtin: true,
            use_count: 0,
            updated_at: "builtin".to_string(),
        },
    ]
}

/// テンプレート ID の形式を検証する（`^[a-z0-9][a-z0-9_-]{0,47}$`）。
pub fn validate_template_id(raw: &str) -> Result<String, String> {
    let id = raw.trim().to_ascii_lowercase();
    if id.is_empty() {
        return Err("Template id must not be empty.".to_string());
    }
    if id.len() > 48 {
        return Err("Template id must be at most 48 characters.".to_string());
    }
    let first = id.as_bytes()[0];
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return Err("Template id must start with an ASCII letter or digit.".to_string());
    }
    if !id
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    {
        return Err(
            "Template id may contain only lowercase letters, digits, '_' and '-'.".to_string(),
        );
    }
    Ok(id)
}

/// 内蔵テンプレート ID かどうかを返す。
pub fn is_builtin_template_id(id: &str) -> bool {
    let norm = id.trim().to_ascii_lowercase();
    builtin_prompt_templates().iter().any(|t| t.id == norm)
}

pub fn store_path(config_dir: &Path) -> PathBuf {
    config_dir.join(PROMPT_TEMPLATES_FILENAME)
}

pub fn load_store(config_dir: &Path) -> PromptTemplateStore {
    let path = store_path(config_dir);
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<PromptTemplateStore>(&s).ok())
        .unwrap_or_else(|| PromptTemplateStore {
            schema_version: 1,
            ..Default::default()
        })
}

/// ストアを `.tmp` -> `rename` で原子的に保存する。
pub fn save_store(config_dir: &Path, store: &PromptTemplateStore) -> Result<(), String> {
    std::fs::create_dir_all(config_dir).map_err(|e| format!("create_dir_all failed: {e}"))?;
    let path = store_path(config_dir);
    let tmp = config_dir.join(format!("{PROMPT_TEMPLATES_FILENAME}.tmp"));
    let body = serde_json::to_string_pretty(store).map_err(|e| format!("serialize failed: {e}"))?;
    std::fs::write(&tmp, body).map_err(|e| format!("write tmp failed: {e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("rename failed: {e}"))?;
    Ok(())
}

/// 内蔵＋カスタムテンプレートを統合したカタログスナップショットを返す。
pub fn list_catalog(config_dir: &Path) -> PromptCatalogSnapshot {
    let store = load_store(config_dir);
    let mut templates = builtin_prompt_templates();
    let builtin_count = templates.len();
    for t in &mut templates {
        t.use_count = *store.usage_counts.get(&t.id).unwrap_or(&0);
    }
    let mut custom_count = 0usize;
    for mut ct in store.custom_templates {
        if templates.iter().any(|b| b.id == ct.id) {
            continue;
        }
        ct.builtin = false;
        ct.use_count = *store.usage_counts.get(&ct.id).unwrap_or(&ct.use_count);
        templates.push(ct);
        custom_count += 1;
    }
    let total_runs = templates.iter().map(|t| t.use_count).sum();
    let total_count = templates.len();
    PromptCatalogSnapshot {
        templates,
        builtin_count,
        custom_count,
        total_count,
        total_runs,
        storage_file: PROMPT_TEMPLATES_FILENAME.to_string(),
    }
}

/// ID または部分一致でテンプレートを検索する。
pub fn find_template(config_dir: &Path, id: &str) -> Option<PromptTemplate> {
    let norm = id.trim().to_ascii_lowercase();
    if norm.is_empty() {
        return None;
    }
    let snap = list_catalog(config_dir);
    snap.templates.into_iter().find(|t| t.id == norm)
}

/// カスタムテンプレートを追加または更新する（内蔵 ID の上書きは 400 拒否）。
pub fn upsert_custom_template(
    config_dir: &Path,
    id: &str,
    title: &str,
    description: Option<&str>,
    category: Option<&str>,
    body: &str,
    persist: bool,
) -> Result<PromptTemplate, String> {
    let clean_id = validate_template_id(id)?;
    if is_builtin_template_id(&clean_id) {
        return Err(format!(
            "Cannot overwrite built-in prompt template '{clean_id}'. Choose a custom id."
        ));
    }
    let clean_body = body.trim();
    if clean_body.is_empty() {
        return Err("Template body must not be empty.".to_string());
    }
    if clean_body.chars().count() > MAX_TEMPLATE_BODY_CHARS {
        return Err(format!(
            "Template body exceeds maximum length ({MAX_TEMPLATE_BODY_CHARS} chars)."
        ));
    }
    let clean_title = if title.trim().is_empty() {
        clean_id.clone()
    } else {
        title.trim().chars().take(64).collect()
    };
    let clean_desc: String = description
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(140).collect())
        .unwrap_or_else(|| clean_title.clone());
    let clean_cat = match category
        .unwrap_or("custom")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "writing" | "dev" | "translate" | "meeting" | "custom" => category
            .unwrap_or("custom")
            .trim()
            .to_ascii_lowercase(),
        _ => "custom".to_string(),
    };
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();

    let mut store = load_store(config_dir);
    let existing_uses = *store.usage_counts.get(&clean_id).unwrap_or(&0);
    let tpl = PromptTemplate {
        id: clean_id.clone(),
        title_ja: clean_title.clone(),
        title_ko: clean_title.clone(),
        title_en: clean_title,
        description_ja: clean_desc.clone(),
        description_ko: clean_desc.clone(),
        description_en: clean_desc,
        category: clean_cat,
        icon: "✨".to_string(),
        body: clean_body.to_string(),
        builtin: false,
        use_count: existing_uses,
        updated_at: now,
    };

    if let Some(pos) = store.custom_templates.iter().position(|t| t.id == clean_id) {
        store.custom_templates[pos] = tpl.clone();
    } else {
        if store.custom_templates.len() >= MAX_CUSTOM_TEMPLATES {
            return Err(format!(
                "Maximum custom prompt templates reached ({MAX_CUSTOM_TEMPLATES})."
            ));
        }
        store.custom_templates.push(tpl.clone());
    }
    if persist {
        save_store(config_dir, &store)?;
    }
    Ok(tpl)
}

/// カスタムテンプレートを削除する（内蔵テンプレート削除は 400 拒否）。
pub fn delete_custom_template(
    config_dir: &Path,
    id: &str,
    persist: bool,
) -> Result<bool, String> {
    let clean_id = validate_template_id(id)?;
    if is_builtin_template_id(&clean_id) {
        return Err(format!(
            "Built-in prompt template '{clean_id}' cannot be deleted."
        ));
    }
    let mut store = load_store(config_dir);
    let before = store.custom_templates.len();
    store.custom_templates.retain(|t| t.id != clean_id);
    if store.custom_templates.len() == before {
        return Err(format!("Custom prompt template '{clean_id}' not found."));
    }
    store.usage_counts.remove(&clean_id);
    if persist {
        save_store(config_dir, &store)?;
    }
    Ok(true)
}

/// カスタムテンプレートを全消去する。
pub fn reset_custom_templates(config_dir: &Path, persist: bool) -> Result<usize, String> {
    let mut store = load_store(config_dir);
    let removed = store.custom_templates.len();
    store.custom_templates.clear();
    if persist {
        save_store(config_dir, &store)?;
    }
    Ok(removed)
}

fn default_lang_label(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Ja => "日本語",
        UiLang::Ko => "한국어",
        UiLang::En => "English",
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

/// テンプレートを変数展開してレンダリング結果を返す（`increment_use=true` で利用回数を加算）。
#[allow(clippy::too_many_arguments)]
pub fn render_prompt_by_id(
    config_dir: &Path,
    id: &str,
    input: Option<&str>,
    clipboard: Option<&str>,
    lang: UiLang,
    extra_args: Option<&BTreeMap<String, String>>,
    increment_use: bool,
    persist: bool,
) -> Result<RenderedPrompt, String> {
    let clean_id = validate_template_id(id)?;
    let Some(mut tpl) = find_template(config_dir, &clean_id) else {
        return Err(format!("Unknown prompt template: '{clean_id}'."));
    };

    let raw_input = input.unwrap_or("").trim();
    let raw_clip = clipboard.unwrap_or("").trim();
    let (eff_input, used_clipboard) = if !raw_input.is_empty() {
        (truncate_chars(raw_input, MAX_INPUT_CHARS), false)
    } else if !raw_clip.is_empty() {
        (truncate_chars(raw_clip, MAX_INPUT_CHARS), true)
    } else {
        (String::new(), false)
    };
    let eff_clip = truncate_chars(raw_clip, MAX_INPUT_CHARS);
    let eff_lang = extra_args
        .and_then(|m| m.get("lang"))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default_lang_label(lang));

    let mut rendered = tpl
        .body
        .replace("{{lang}}", eff_lang)
        .replace("{{clipboard}}", &eff_clip);

    if let Some(map) = extra_args {
        for (k, v) in map {
            if k == "input" || k == "clipboard" || k == "lang" {
                continue;
            }
            let pat = format!("{{{{{k}}}}}");
            if rendered.contains(&pat) {
                rendered = rendered.replace(&pat, &truncate_chars(v.trim(), MAX_INPUT_CHARS));
            }
        }
    }

    let mut missing_vars = Vec::new();
    let input_override = extra_args
        .and_then(|m| m.get("input"))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let final_input = input_override
        .map(|s| truncate_chars(s, MAX_INPUT_CHARS))
        .unwrap_or(eff_input);
    if rendered.contains("{{input}}") {
        if final_input.is_empty() {
            missing_vars.push("input".to_string());
            rendered = rendered.replace("{{input}}", "(no input provided)");
        } else {
            rendered = rendered.replace("{{input}}", &final_input);
        }
    }

    if increment_use {
        let mut store = load_store(config_dir);
        let entry = store.usage_counts.entry(tpl.id.clone()).or_insert(0);
        *entry = entry.saturating_add(1);
        tpl.use_count = *entry;
        if persist {
            let _ = save_store(config_dir, &store);
        }
    }

    let redacted_preview = truncate_chars(&redact_agent_secrets(&rendered), 280);
    Ok(RenderedPrompt {
        id: tpl.id.clone(),
        title: tpl.title(lang).to_string(),
        category: tpl.category.clone(),
        builtin: tpl.builtin,
        prompt_text: rendered,
        redacted_preview,
        used_clipboard,
        missing_vars,
        use_count: tpl.use_count,
    })
}

/// HTTP `GET /api/prompts`・MCP `nanikaai://prompts` 向けシークレット保護済み JSON を生成する。
pub fn catalog_status_json(config_dir: &Path, lang: UiLang) -> Value {
    let snap = list_catalog(config_dir);
    let items: Vec<Value> = snap
        .templates
        .iter()
        .map(|t| {
            let args = t.extract_arguments(lang);
            json!({
                "id": t.id,
                "title": t.title(lang),
                "description": t.description(lang),
                "category": t.category,
                "icon": t.icon,
                "builtin": t.builtin,
                "use_count": t.use_count,
                "updated_at": t.updated_at,
                "arguments": args,
                "body_preview": truncate_chars(&redact_agent_secrets(&t.body), 160),
            })
        })
        .collect();
    json!({
        "builtin_count": snap.builtin_count,
        "custom_count": snap.custom_count,
        "total_count": snap.total_count,
        "total_runs": snap.total_runs,
        "storage_file": snap.storage_file,
        "mcp_prompts_supported": true,
        "templates": items,
    })
}

/// MCP `prompts/list` 仕様準拠の配列を生成する。
pub fn mcp_prompts_list_json(config_dir: &Path, lang: UiLang) -> Vec<Value> {
    let snap = list_catalog(config_dir);
    snap.templates
        .iter()
        .map(|t| {
            let args: Vec<Value> = t
                .extract_arguments(lang)
                .into_iter()
                .map(|a| {
                    json!({
                        "name": a.name,
                        "description": a.description,
                        "required": a.required,
                    })
                })
                .collect();
            json!({
                "name": t.id,
                "title": t.title(lang),
                "description": t.description(lang),
                "arguments": args,
            })
        })
        .collect()
}

/// MCP `prompts/get` 仕様準拠の `GetPromptResult` JSON を生成する。
pub fn mcp_prompts_get_json(
    config_dir: &Path,
    name: &str,
    arguments: &BTreeMap<String, String>,
    lang: UiLang,
    persist: bool,
) -> Result<Value, String> {
    let input = arguments.get("input").map(String::as_str);
    let clipboard = arguments.get("clipboard").map(String::as_str);
    let rendered = render_prompt_by_id(
        config_dir,
        name,
        input,
        clipboard,
        lang,
        Some(arguments),
        false,
        persist,
    )?;
    Ok(json!({
        "description": format!("{} ({})", rendered.title, rendered.id),
        "messages": [
            {
                "role": "user",
                "content": {
                    "type": "text",
                    "text": rendered.prompt_text,
                }
            }
        ]
    }))
}

/// 無スクロール・コンパクト吹出しハブ Sakura Script を生成する（`SPEC-AI-10`）。
///
/// 重要規約: `\q[...]` 選択肢タグの間に `\n` を入れない（縦溢れ防止）。
pub fn build_prompt_hub_script_from_snapshot(
    snap: &PromptCatalogSnapshot,
    page: usize,
    lang: UiLang,
) -> String {
    let b_cnt = snap.builtin_count;
    let c_cnt = snap.custom_count;
    let runs = snap.total_runs;
    let custom_preview = snap
        .templates
        .iter()
        .filter(|t| !t.builtin)
        .take(2)
        .map(|t| format!("/prompt run {}", escape_sakura_plain(&t.id)))
        .collect::<Vec<_>>()
        .join(" · ");

    let mut out = String::with_capacity(512);
    out.push_str("\\_q\\0\\s[5]");
    if page == 0 {
        match lang {
            UiLang::Ko => {
                out.push_str(&format!(
                    "✨ 프롬프트 템플릿 허브 (기본 {b_cnt} · 사용자 {c_cnt} · 실행 {runs}회)\\n"
                ));
                out.push_str("• 클립보드/입력 자동 결합 · MCP prompts/list 네이티브 연동\\n");
                if custom_preview.is_empty() {
                    out.push_str("• 추가: /prompt add <id> <제목> :: <본문 ({{input}})>");
                } else {
                    out.push_str(&format!("• 사용자 프리셋: {custom_preview}"));
                }
                out.push_str(
                    "\\q[📝 클립보드 요약,__prompt_run_summarize__]\\q[🌐 클립보드 번역,__prompt_run_translate__]\\q[🔎 코드·커밋·더보기 ▶,__prompt_more__]",
                );
            }
            UiLang::Ja => {
                out.push_str(&format!(
                    "✨ プロンプトテンプレートハブ (内蔵 {b_cnt}・カスタム {c_cnt}・実行 {runs}回)\\n"
                ));
                out.push_str("• クリップボード自動結合・MCP prompts/list ネイティブ対応\\n");
                if custom_preview.is_empty() {
                    out.push_str("• 追加: /prompt add <id> <題名> :: <本文 ({{input}})>");
                } else {
                    out.push_str(&format!("• カスタム: {custom_preview}"));
                }
                out.push_str(
                    "\\q[📝 クリップ要約,__prompt_run_summarize__]\\q[🌐 クリップ翻訳,__prompt_run_translate__]\\q[🔎 コード・他 ▶,__prompt_more__]",
                );
            }
            UiLang::En => {
                out.push_str(&format!(
                    "✨ Prompt Templates Hub (Built-in {b_cnt} · Custom {c_cnt} · Runs {runs})\\n"
                ));
                out.push_str("• Auto-binds clipboard/input · Native MCP prompts/list\\n");
                if custom_preview.is_empty() {
                    out.push_str("• Add: /prompt add <id> <title> :: <body ({{input}})>");
                } else {
                    out.push_str(&format!("• Custom: {custom_preview}"));
                }
                out.push_str(
                    "\\q[📝 Summarize Clip,__prompt_run_summarize__]\\q[🌐 Translate Clip,__prompt_run_translate__]\\q[🔎 Dev & More ▶,__prompt_more__]",
                );
            }
        }
    } else {
        match lang {
            UiLang::Ko => {
                out.push_str(&format!(
                    "✨ 워크플로우 템플릿 (2/2 · 기본 {b_cnt} · 사용자 {c_cnt})\\n"
                ));
                out.push_str("• 🔎 코드리뷰 · 🏷 커밋메시지 · ✉ 메일 · ✅ 회의 액션\\n");
                out.push_str("• 오프라인 복사: /prompt copy <id> [텍스트]");
                out.push_str(
                    "\\q[🔎 코드 리뷰,__prompt_run_code_review__]\\q[🏷 커밋 메시지,__prompt_run_commit_msg__]\\q[✅ 회의 액션 · ←이전,__prompt_run_meeting_actions__]",
                );
            }
            UiLang::Ja => {
                out.push_str(&format!(
                    "✨ ワークフローテンプレート (2/2・内蔵 {b_cnt}・カスタム {c_cnt})\\n"
                ));
                out.push_str("• 🔎 コードレビュー・🏷 コミット・✉ メール・✅ 会議抽出\\n");
                out.push_str("• オフライン複製: /prompt copy <id> [テキスト]");
                out.push_str(
                    "\\q[🔎 コードレビュー,__prompt_run_code_review__]\\q[🏷 コミット作成,__prompt_run_commit_msg__]\\q[✅ 会議アクション,__prompt_run_meeting_actions__]",
                );
            }
            UiLang::En => {
                out.push_str(&format!(
                    "✨ Workflow Templates (2/2 · Built-in {b_cnt} · Custom {c_cnt})\\n"
                ));
                out.push_str("• 🔎 Code Review · 🏷 Commit · ✉ Email · ✅ Meeting Actions\\n");
                out.push_str("• Offline copy: /prompt copy <id> [text]");
                out.push_str(
                    "\\q[🔎 Code Review,__prompt_run_code_review__]\\q[🏷 Commit Msg,__prompt_run_commit_msg__]\\q[✅ Meeting Actions,__prompt_run_meeting_actions__]",
                );
            }
        }
    }
    out.push_str("\\_q\\e");
    out
}

pub fn build_prompt_hub_script(config_dir: &Path, page: usize, lang: UiLang) -> String {
    let snap = list_catalog(config_dir);
    build_prompt_hub_script_from_snapshot(&snap, page, lang)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "nanikaai_prompt_test_{}_{}",
            name,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("create temp dir");
        p
    }

    #[test]
    fn builtin_catalog_has_six_valid_presets() {
        let presets = builtin_prompt_templates();
        assert_eq!(presets.len(), 6);
        for p in &presets {
            assert!(validate_template_id(&p.id).is_ok());
            assert!(p.builtin);
            assert!(p.body.contains("{{input}}"));
            assert!(!p.title_ko.is_empty() && !p.title_ja.is_empty() && !p.title_en.is_empty());
        }
    }

    #[test]
    fn custom_crud_and_builtin_protection() {
        let dir = temp_dir("crud");
        assert!(upsert_custom_template(&dir, "summarize", "Dup", None, None, "x", true).is_err());
        assert!(delete_custom_template(&dir, "summarize", true).is_err());
        assert!(upsert_custom_template(&dir, "bad id!", "Bad", None, None, "x", true).is_err());
        assert!(upsert_custom_template(&dir, "my_tpl", "Empty", None, None, "   ", true).is_err());

        let created = upsert_custom_template(
            &dir,
            "daily_standup",
            "Daily Standup",
            Some("Format standup updates"),
            Some("meeting"),
            "Create a concise standup update in {{lang}}:\n{{input}}",
            true,
        )
        .expect("create custom template");
        assert_eq!(created.id, "daily_standup");
        assert!(!created.builtin);

        let snap = list_catalog(&dir);
        assert_eq!(snap.builtin_count, 6);
        assert_eq!(snap.custom_count, 1);
        assert_eq!(snap.total_count, 7);

        let rendered = render_prompt_by_id(
            &dir,
            "daily_standup",
            None,
            Some("Finished SPEC-AI-10 prototype"),
            UiLang::Ko,
            None,
            true,
            true,
        )
        .expect("render with clipboard fallback");
        assert!(rendered.used_clipboard);
        assert_eq!(rendered.use_count, 1);
        assert!(rendered.prompt_text.contains("한국어"));
        assert!(rendered.prompt_text.contains("Finished SPEC-AI-10 prototype"));

        assert!(delete_custom_template(&dir, "daily_standup", true).expect("delete custom"));
        assert_eq!(list_catalog(&dir).custom_count, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn render_redacts_secrets_in_preview_and_mcp_prompts_work() {
        let dir = temp_dir("mcp");
        let syn_tok = ["ghp", "_1234567890abcdef1234567890abcdef1234"].concat();
        let rendered = render_prompt_by_id(
            &dir,
            "summarize",
            Some(&format!("Release notes with token {syn_tok}")),
            None,
            UiLang::En,
            None,
            false,
            false,
        )
        .expect("render");
        assert!(
            !rendered.redacted_preview.contains(&syn_tok),
            "secret must be redacted in preview"
        );
        assert!(rendered.redacted_preview.contains("[REDACTED]"));

        let list = mcp_prompts_list_json(&dir, UiLang::Ko);
        assert!(list.len() >= 6);
        assert!(list.iter().any(|p| p["name"] == "summarize"));

        let mut args = BTreeMap::new();
        args.insert("input".to_string(), "Hello world".to_string());
        let got = mcp_prompts_get_json(&dir, "translate", &args, UiLang::Ko, false)
            .expect("mcp prompts/get");
        let txt = got["messages"][0]["content"]["text"].as_str().unwrap_or("");
        assert!(txt.contains("Hello world"));
        assert!(txt.contains("한국어"));

        assert!(mcp_prompts_get_json(&dir, "nonexistent", &args, UiLang::Ko, false).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn balloon_hub_has_zero_newlines_between_choices_and_no_garbled_cross() {
        let dir = temp_dir("hub");
        for lang in [UiLang::Ko, UiLang::Ja, UiLang::En] {
            for page in [0usize, 1usize] {
                let script = build_prompt_hub_script(&dir, page, lang);
                assert!(!script.contains('\u{2715}'), "must never use U+2715");
                assert!(
                    !script.contains("]\\n\\q["),
                    "must never place newline between \\q tags: {script}"
                );
                assert!(script.contains("\\q["));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
