use crate::accessory_utils::sanitize_clipboard_for_ai;
use crate::agent_engine::wrap_untrusted_data;
use crate::builtin_tools::is_sensitive_path;
use crate::companion_extras::is_blocked_drop_target;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

/// Maximum number of registered local knowledge folders.
pub const MAX_KNOWLEDGE_FOLDERS: usize = 8;
/// Maximum directory recursion depth when scanning a knowledge folder.
const MAX_SCAN_DEPTH: usize = 5;
/// Maximum number of markdown/text files indexed per build to guarantee sub-second SLA.
const MAX_INDEXED_FILES: usize = 200;
/// Maximum size in bytes for a single indexed document (512 KiB).
const MAX_FILE_BYTES: u64 = 512 * 1024;
/// Maximum total chunks retained in memory.
const MAX_INDEXED_CHUNKS: usize = 2000;
/// Target character length per text chunk.
const CHUNK_TARGET_CHARS: usize = 420;
/// Maximum snippet characters returned per search hit.
const MAX_SNIPPET_CHARS: usize = 260;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeChunk {
    pub doc_id: usize,
    pub file_name: String,
    pub rel_path: String,
    pub heading: String,
    pub line_start: usize,
    pub text: String,
    #[serde(skip)]
    term_freqs: HashMap<String, usize>,
    #[serde(skip)]
    token_len: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeSearchHit {
    pub citation: String,
    pub file_name: String,
    pub rel_path: String,
    pub heading: String,
    pub line_start: usize,
    pub score: f32,
    pub snippet: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct KnowledgeIndexStats {
    pub folder_count: usize,
    pub file_count: usize,
    pub chunk_count: usize,
    pub skipped_secret_chunks: usize,
    pub skipped_files: usize,
    pub indexed_files: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct LocalKnowledgeIndex {
    pub stats: KnowledgeIndexStats,
    chunks: Vec<KnowledgeChunk>,
    doc_freqs: HashMap<String, usize>,
    avg_doc_len: f64,
    fingerprint: String,
}

/// Returns true if the file extension is supported for offline local RAG indexing.
pub fn is_indexable_note_extension(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(ext.as_str(), "md" | "markdown" | "txt")
}

/// Validates and canonicalizes a user-supplied knowledge folder path.
/// Blocks sensitive directories (`.ssh`, `.aws`, `.nanikaai`, root `/`, OS system dirs, user home root).
pub fn validate_knowledge_folder(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Folder path must not be empty.".to_string());
    }
    let expanded = if let Some(rest) = trimmed.strip_prefix("~/").or_else(|| trimmed.strip_prefix("~\\")) {
        home_dir_path().join(rest)
    } else if trimmed == "~" {
        return Err("Blocked: registering the entire home directory root is not allowed. Choose a dedicated notes subfolder.".to_string());
    } else {
        PathBuf::from(trimmed)
    };

    let canon = fs::canonicalize(&expanded)
        .map_err(|_| format!("Folder does not exist or is not accessible: '{trimmed}'"))?;
    if !canon.is_dir() {
        return Err(format!("Path is not a directory: '{trimmed}'"));
    }

    // Disallow filesystem root, home root, and critical OS system directories.
    if canon.parent().is_none() {
        return Err("Blocked: filesystem root cannot be registered as a knowledge folder.".to_string());
    }
    if let Ok(home_canon) = fs::canonicalize(home_dir_path()) {
        if canon == home_canon {
            return Err("Blocked: registering the entire home directory root is not allowed. Choose a dedicated notes subfolder.".to_string());
        }
    }
    let norm_low = canon.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    let norm_stripped = norm_low.strip_prefix("//?/").unwrap_or(&norm_low);
    for forbidden_prefix in [
        "/etc",
        "/system",
        "/usr",
        "/bin",
        "/sbin",
        "/private/etc",
        "/private/var/db",
        "/private/var/root",
        "/private/var/log",
        "c:/windows",
    ] {
        if norm_stripped == forbidden_prefix
            || norm_stripped.starts_with(&format!("{forbidden_prefix}/"))
        {
            return Err("Blocked: system directory cannot be registered as a knowledge folder.".to_string());
        }
    }
    if is_sensitive_path(&canon) || is_blocked_drop_target(&canon) {
        return Err("Blocked: sensitive or credential directory cannot be registered.".to_string());
    }
    for comp in canon.components() {
        let s = comp.as_os_str().to_string_lossy().to_ascii_lowercase();
        if matches!(
            s.as_str(),
            ".ssh"
                | ".aws"
                | ".gnupg"
                | ".nanikaai"
                | ".git"
                | ".kube"
                | ".config"
                | "library"
                | "appdata"
        ) {
            return Err("Blocked: hidden or OS application-data directory cannot be registered.".to_string());
        }
    }
    Ok(canon)
}

fn home_dir_path() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn is_cjk_or_kana_or_hangul(c: char) -> bool {
    matches!(
        c as u32,
        0x3040..=0x309F // Hiragana
            | 0x30A0..=0x30FF // Katakana
            | 0x3400..=0x4DBF // CJK Ext A
            | 0x4E00..=0x9FFF // CJK Unified
            | 0xAC00..=0xD7AF // Hangul Syllables
            | 0xFF65..=0xFF9F // Halfwidth Katakana
    )
}

/// Hybrid pure-Rust tokenizer supporting Japanese, Korean, and English:
/// - Lowercased ASCII alphanumeric words (`len >= 2`)
/// - Unicode CJK/Kana/Hangul character bigrams (with unigram fallback for single chars)
pub fn tokenize_for_rag(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut ascii_buf = String::new();
    let mut cjk_buf: Vec<char> = Vec::new();

    let flush_ascii = |buf: &mut String, out: &mut Vec<String>| {
        if buf.len() >= 2 {
            out.push(buf.to_ascii_lowercase());
        }
        buf.clear();
    };
    let flush_cjk = |buf: &mut Vec<char>, out: &mut Vec<String>| {
        if buf.len() == 1 {
            out.push(buf[0].to_string());
        } else if buf.len() >= 2 {
            for win in buf.windows(2) {
                let mut s = String::with_capacity(8);
                s.push(win[0]);
                s.push(win[1]);
                out.push(s);
            }
        }
        buf.clear();
    };

    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            flush_cjk(&mut cjk_buf, &mut tokens);
            if ch != '-' && ch != '_' {
                ascii_buf.push(ch);
            } else {
                flush_ascii(&mut ascii_buf, &mut tokens);
            }
        } else if is_cjk_or_kana_or_hangul(ch) {
            flush_ascii(&mut ascii_buf, &mut tokens);
            cjk_buf.push(ch);
        } else {
            flush_ascii(&mut ascii_buf, &mut tokens);
            flush_cjk(&mut cjk_buf, &mut tokens);
        }
    }
    flush_ascii(&mut ascii_buf, &mut tokens);
    flush_cjk(&mut cjk_buf, &mut tokens);
    tokens
}

fn contains_secret_in_chunk(text: &str) -> bool {
    matches!(sanitize_clipboard_for_ai(text), Err(ref e) if e == "secret_detected")
}

/// Splits Markdown/plain text into heading-aware readable chunks with 1-based start line numbers.
fn chunk_markdown_document(
    file_name: &str,
    rel_path: &str,
    content: &str,
    next_doc_id: &mut usize,
    skipped_secret_chunks: &mut usize,
) -> Vec<KnowledgeChunk> {
    let mut out = Vec::new();
    let mut current_heading = String::new();
    let mut buf = String::new();
    let mut buf_start_line: usize = 1;

    let flush_chunk = |buf: &mut String,
                       start_line: usize,
                       heading: &str,
                       out: &mut Vec<KnowledgeChunk>,
                       next_id: &mut usize,
                       skipped_secrets: &mut usize| {
        let trimmed = buf.trim();
        if trimmed.is_empty() {
            buf.clear();
            return;
        }
        if contains_secret_in_chunk(trimmed) {
            *skipped_secrets += 1;
            buf.clear();
            return;
        }
        let tokens = tokenize_for_rag(&format!("{heading} {trimmed}"));
        if tokens.is_empty() {
            buf.clear();
            return;
        }
        let mut tf: HashMap<String, usize> = HashMap::new();
        for tok in &tokens {
            *tf.entry(tok.clone()).or_insert(0) += 1;
        }
        let id = *next_id;
        *next_id += 1;
        out.push(KnowledgeChunk {
            doc_id: id,
            file_name: file_name.to_string(),
            rel_path: rel_path.to_string(),
            heading: heading.to_string(),
            line_start: start_line,
            text: trimmed.to_string(),
            term_freqs: tf,
            token_len: tokens.len(),
        });
        buf.clear();
    };

    for (idx, raw_line) in content.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim();
        if trimmed.starts_with('#') {
            let h_text = trimmed.trim_start_matches('#').trim();
            if !h_text.is_empty() {
                flush_chunk(
                    &mut buf,
                    buf_start_line,
                    &current_heading,
                    &mut out,
                    next_doc_id,
                    skipped_secret_chunks,
                );
                current_heading = h_text.chars().take(80).collect();
                buf_start_line = line_no;
                continue;
            }
        }
        if trimmed.is_empty() {
            if buf.chars().count() >= CHUNK_TARGET_CHARS / 2 {
                flush_chunk(
                    &mut buf,
                    buf_start_line,
                    &current_heading,
                    &mut out,
                    next_doc_id,
                    skipped_secret_chunks,
                );
            }
            continue;
        }
        if buf.is_empty() {
            buf_start_line = line_no;
        } else {
            buf.push('\n');
        }
        buf.push_str(trimmed);
        if buf.chars().count() >= CHUNK_TARGET_CHARS {
            flush_chunk(
                &mut buf,
                buf_start_line,
                &current_heading,
                &mut out,
                next_doc_id,
                skipped_secret_chunks,
            );
        }
    }
    flush_chunk(
        &mut buf,
        buf_start_line,
        &current_heading,
        &mut out,
        next_doc_id,
        skipped_secret_chunks,
    );
    out
}

fn collect_safe_note_files(
    canon_root: &Path,
    dir: &Path,
    depth: usize,
    out: &mut Vec<(PathBuf, String, u64, u64)>,
    skipped_files: &mut usize,
) {
    if depth > MAX_SCAN_DEPTH || out.len() >= MAX_INDEXED_FILES {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();

    for path in entries {
        if out.len() >= MAX_INDEXED_FILES {
            break;
        }
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.is_empty()
            || name.starts_with('.')
            || matches!(name, "node_modules" | "target" | "dist" | "__pycache__")
        {
            *skipped_files += 1;
            continue;
        }

        // Resolve symlinks and ensure target stays strictly inside `canon_root`.
        let Ok(canon_path) = fs::canonicalize(&path) else {
            *skipped_files += 1;
            continue;
        };
        if !canon_path.starts_with(canon_root) {
            *skipped_files += 1;
            continue;
        }
        if is_sensitive_path(&canon_path) || is_blocked_drop_target(&canon_path) {
            *skipped_files += 1;
            continue;
        }

        if canon_path.is_dir() {
            collect_safe_note_files(canon_root, &canon_path, depth + 1, out, skipped_files);
        } else if canon_path.is_file() {
            if !is_indexable_note_extension(&canon_path) {
                continue;
            }
            let Ok(meta) = fs::metadata(&canon_path) else {
                *skipped_files += 1;
                continue;
            };
            if meta.len() == 0 || meta.len() > MAX_FILE_BYTES {
                *skipped_files += 1;
                continue;
            }
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let rel = canon_path
                .strip_prefix(canon_root)
                .unwrap_or(&canon_path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((canon_path, rel, mtime, meta.len()));
        }
    }
}

/// Builds a fresh offline BM25 + CJK 2-gram index across the given local folders.
pub fn build_knowledge_index(folders: &[String]) -> LocalKnowledgeIndex {
    let mut index = LocalKnowledgeIndex::default();
    let mut seen_roots: HashSet<PathBuf> = HashSet::new();
    let mut collected: Vec<(PathBuf, String, u64, u64)> = Vec::new();
    let mut skipped_files = 0usize;

    for raw in folders.iter().take(MAX_KNOWLEDGE_FOLDERS) {
        let Ok(canon_root) = validate_knowledge_folder(raw) else {
            skipped_files += 1;
            continue;
        };
        if !seen_roots.insert(canon_root.clone()) {
            continue;
        }
        let root_label = canon_root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("notes")
            .to_string();
        let before_len = collected.len();
        collect_safe_note_files(&canon_root, &canon_root, 0, &mut collected, &mut skipped_files);
        for item in &mut collected[before_len..] {
            item.1 = format!("{root_label}/{}", item.1);
        }
    }

    let mut next_doc_id = 0usize;
    let mut skipped_secret_chunks = 0usize;
    let mut indexed_files = Vec::new();
    let mut fp_parts = Vec::with_capacity(collected.len());

    for (path, rel_path, mtime, size) in &collected {
        if index.chunks.len() >= MAX_INDEXED_CHUNKS {
            break;
        }
        let Ok(raw_bytes) = fs::read(path) else {
            skipped_files += 1;
            continue;
        };
        let content = String::from_utf8_lossy(&raw_bytes);
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("note.md");
        let file_chunks = chunk_markdown_document(
            file_name,
            rel_path,
            &content,
            &mut next_doc_id,
            &mut skipped_secret_chunks,
        );
        if !file_chunks.is_empty() {
            indexed_files.push(rel_path.clone());
            fp_parts.push(format!("{rel_path}:{mtime}:{size}"));
            let remaining = MAX_INDEXED_CHUNKS.saturating_sub(index.chunks.len());
            index.chunks.extend(file_chunks.into_iter().take(remaining));
        }
    }

    let mut df: HashMap<String, usize> = HashMap::new();
    let mut total_tokens = 0usize;
    for chunk in &index.chunks {
        total_tokens += chunk.token_len;
        for term in chunk.term_freqs.keys() {
            *df.entry(term.clone()).or_insert(0) += 1;
        }
    }

    index.doc_freqs = df;
    index.avg_doc_len = if index.chunks.is_empty() {
        1.0
    } else {
        (total_tokens as f64) / (index.chunks.len() as f64)
    };
    index.fingerprint = fp_parts.join("|");
    index.stats = KnowledgeIndexStats {
        folder_count: seen_roots.len(),
        file_count: indexed_files.len(),
        chunk_count: index.chunks.len(),
        skipped_secret_chunks,
        skipped_files,
        indexed_files,
    };
    index
}

impl LocalKnowledgeIndex {
    /// Executes an Okapi BM25 search over indexed chunks and returns cited snippets.
    pub fn search(&self, query: &str, top_k: usize) -> Vec<KnowledgeSearchHit> {
        let q_tokens = tokenize_for_rag(query);
        if q_tokens.is_empty() || self.chunks.is_empty() {
            return Vec::new();
        }
        let k_limit = top_k.clamp(1, 10);
        let n_docs = self.chunks.len() as f64;
        let k1 = 1.5_f64;
        let b = 0.75_f64;

        // Deduplicate query terms while keeping occurrence weight capped at 2.
        let mut q_weights: HashMap<&str, f64> = HashMap::new();
        for tok in &q_tokens {
            let entry = q_weights.entry(tok.as_str()).or_insert(0.0);
            *entry = (*entry + 1.0).min(2.0);
        }

        let mut scored: Vec<(usize, f64)> = Vec::new();
        for (idx, chunk) in self.chunks.iter().enumerate() {
            let dl = chunk.token_len.max(1) as f64;
            let mut score = 0.0_f64;
            for (term, &qw) in &q_weights {
                let Some(&tf) = chunk.term_freqs.get(*term) else {
                    continue;
                };
                let df = *self.doc_freqs.get(*term).unwrap_or(&0) as f64;
                let idf = ((n_docs - df + 0.5) / (df + 0.5) + 1.0).ln();
                let tf_f = tf as f64;
                let denom = tf_f + k1 * (1.0 - b + b * (dl / self.avg_doc_len.max(1.0)));
                score += qw * idf * (tf_f * (k1 + 1.0) / denom);
            }
            if score > 0.0 {
                scored.push((idx, score));
            }
        }

        scored.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        scored
            .into_iter()
            .take(k_limit)
            .map(|(idx, sc)| {
                let c = &self.chunks[idx];
                let snippet: String = if c.text.chars().count() > MAX_SNIPPET_CHARS {
                    format!(
                        "{}…",
                        c.text.chars().take(MAX_SNIPPET_CHARS).collect::<String>()
                    )
                } else {
                    c.text.clone()
                };
                KnowledgeSearchHit {
                    citation: format!("{}#L{}", c.rel_path, c.line_start),
                    file_name: c.file_name.clone(),
                    rel_path: c.rel_path.clone(),
                    heading: c.heading.clone(),
                    line_start: c.line_start,
                    score: (sc * 100.0).round() as f32 / 100.0,
                    snippet,
                }
            })
            .collect()
    }
}

/// Formats search hits wrapped in `<untrusted_data type="local_knowledge">` for safe LLM injection.
pub fn format_hits_as_untrusted_context(query: &str, hits: &[KnowledgeSearchHit]) -> String {
    if hits.is_empty() {
        return String::new();
    }
    let mut body = format!("Query: {query}\n");
    for (i, h) in hits.iter().enumerate() {
        let head = if h.heading.is_empty() {
            String::new()
        } else {
            format!(" ({})", h.heading)
        };
        body.push_str(&format!(
            "[{}] {}{} [score={:.2}]\n{}\n\n",
            i + 1,
            h.citation,
            head,
            h.score,
            h.snippet
        ));
    }
    wrap_untrusted_data("local_knowledge", &body)
}

#[derive(Default)]
struct CachedRagState {
    folders_key: Vec<String>,
    index: LocalKnowledgeIndex,
}

fn global_rag_cache() -> &'static Mutex<CachedRagState> {
    static CACHE: OnceLock<Mutex<CachedRagState>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(CachedRagState::default()))
}

/// Computes a lightweight fingerprint across registered folders to detect file edits without re-reading bodies.
fn quick_folders_signature(folders: &[String]) -> String {
    let mut sigs = Vec::new();
    let mut ignored_skip = 0usize;
    let mut files = Vec::new();
    for raw in folders.iter().take(MAX_KNOWLEDGE_FOLDERS) {
        let Ok(canon) = validate_knowledge_folder(raw) else {
            continue;
        };
        let before = files.len();
        collect_safe_note_files(&canon, &canon, 0, &mut files, &mut ignored_skip);
        let root_label = canon
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("notes");
        for item in &mut files[before..] {
            item.1 = format!("{root_label}/{}", item.1);
            sigs.push(format!("{}:{}:{}", item.1, item.2, item.3));
        }
    }
    sigs.join("|")
}

/// Returns current stats for registered folders, rebuilding the cached index only when changed or forced.
pub fn get_or_refresh_knowledge_index(
    folders: &[String],
    force_rebuild: bool,
) -> LocalKnowledgeIndex {
    if folders.is_empty() {
        return LocalKnowledgeIndex::default();
    }
    let sig = if force_rebuild {
        String::new()
    } else {
        quick_folders_signature(folders)
    };
    let mut guard = global_rag_cache().lock().unwrap_or_else(|e| e.into_inner());
    if !force_rebuild && guard.folders_key == folders && guard.index.fingerprint == sig {
        return guard.index.clone();
    }
    let rebuilt = build_knowledge_index(folders);
    guard.folders_key = folders.to_vec();
    guard.index = rebuilt.clone();
    rebuilt
}

/// Convenience helper: refreshes cache if needed and searches in-place without cloning the full index.
pub fn search_knowledge_folders(
    folders: &[String],
    query: &str,
    top_k: usize,
) -> (KnowledgeIndexStats, Vec<KnowledgeSearchHit>) {
    if folders.is_empty() {
        return (KnowledgeIndexStats::default(), Vec::new());
    }
    let clipped_query: String = query.trim().chars().take(300).collect();
    let sig = quick_folders_signature(folders);
    let mut guard = global_rag_cache().lock().unwrap_or_else(|e| e.into_inner());
    if guard.folders_key != folders || guard.index.fingerprint != sig {
        guard.index = build_knowledge_index(folders);
        guard.folders_key = folders.to_vec();
    }
    let hits = guard.index.search(&clipped_query, top_k);
    (guard.index.stats.clone(), hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    fn temp_notes_dir(tag: &str) -> PathBuf {
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        // Avoid std::env::temp_dir() because on Windows it lives under AppData\Local\Temp,
        // which validate_knowledge_folder intentionally blocks as an OS app-data directory.
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("tmp_rag_tests");
        let dir = base.join(format!("nanikaai_rag_{tag}_{}_{}", std::process::id(), ns));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn tokenizer_handles_japanese_korean_and_english() {
        let toks = tokenize_for_rag("Rust軽量RAGでローカル検索 로컬메모");
        assert!(toks.contains(&"rust".to_string()));
        assert!(toks.contains(&"rag".to_string()));
        assert!(toks.contains(&"軽量".to_string()));
        assert!(toks.contains(&"検索".to_string()));
        assert!(toks.contains(&"로컬".to_string()));
        assert!(toks.contains(&"메모".to_string()));
    }

    #[test]
    fn indexes_markdown_and_ranks_relevant_citations() {
        let dir = temp_notes_dir("rank");
        fs::write(
            dir.join("architecture.md"),
            "# MCP Server\nNanikaAi exposes a local Streamable HTTP MCP server on loopback 127.0.0.1.\n\n## 音声読み上げ\nAivisSpeechを使った感情朗読で小説を読み上げます。\n",
        )
        .unwrap();
        fs::write(
            dir.join("daily_memo.txt"),
            "今日の買い物リスト：牛乳とコーヒー豆とパンを買う。\n로컬 지식 검색 메모 테스트입니다.\n",
        )
        .unwrap();

        let idx = build_knowledge_index(&[dir.to_string_lossy().to_string()]);
        assert_eq!(idx.stats.folder_count, 1);
        assert_eq!(idx.stats.file_count, 2);
        assert!(idx.stats.chunk_count >= 2);

        let hits_ja = idx.search("感情朗読 AivisSpeech", 3);
        assert!(!hits_ja.is_empty());
        assert_eq!(hits_ja[0].file_name, "architecture.md");
        assert!(hits_ja[0].citation.contains("architecture.md#L"));

        let hits_ko = idx.search("로컬 지식 검색", 3);
        assert!(!hits_ko.is_empty());
        assert_eq!(hits_ko[0].file_name, "daily_memo.txt");

        let xml = format_hits_as_untrusted_context("感情朗読", &hits_ja);
        assert!(xml.contains("<untrusted_data source=\"local_knowledge\">"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn blocks_sensitive_files_secret_chunks_and_system_dirs() {
        assert!(validate_knowledge_folder("/").is_err());
        assert!(validate_knowledge_folder("~").is_err());
        assert!(validate_knowledge_folder("/etc").is_err());

        let dir = temp_notes_dir("sec");
        fs::write(dir.join(".env"), "SECRET_VAL=123456").unwrap();
        let secret_line = format!(
            "# Safe Note\nNormal planning text.\n\n# Secret Section\n{}=demo_secret_123456\n",
            ["api", "_key"].concat()
        );
        fs::write(dir.join("mixed.md"), secret_line).unwrap();

        let idx = build_knowledge_index(&[dir.to_string_lossy().to_string()]);
        assert_eq!(idx.stats.file_count, 1);
        assert_eq!(idx.stats.skipped_secret_chunks, 1);
        let bad_hits = idx.search("demo_secret_123456", 5);
        assert!(bad_hits.is_empty());
        let ok_hits = idx.search("Normal planning", 5);
        assert_eq!(ok_hits.len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }
}
