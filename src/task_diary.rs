use crate::gui::TextRenderer;
use crate::i18n::UiLang;
use crate::shell_parser::RgbaBitmap;
use chrono::Local;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

pub const DIARY_LOGICAL_W: u32 = 720;
pub const DIARY_LOGICAL_H: u32 = 470;
pub const DIARY_MIN_W: u32 = 520;
pub const DIARY_MAX_W: u32 = 1280;
pub const DIARY_MIN_H: u32 = 340;
pub const DIARY_MAX_H: u32 = 860;
/// Maximum number of recent task diary runs retained in `~/.nanikaai/diary_history.json`.
pub const MAX_DIARY_HISTORY: usize = 20;
/// Hit-test rect for the top-right close button at default size (logical coords).
pub const DIARY_CLOSE_RECT: (f32, f32, f32, f32) = (668.0, 26.0, 26.0, 26.0);

/// Clamp diary logical dimensions into a safe, readable open-book range.
pub fn clamp_diary_size(w: u32, h: u32) -> (u32, u32) {
    (w.clamp(DIARY_MIN_W, DIARY_MAX_W), h.clamp(DIARY_MIN_H, DIARY_MAX_H))
}

#[derive(Debug, Clone, Copy)]
struct DiaryLayoutMetrics {
    lw: f32,
    lh: f32,
    spine: f32,
    page_h: f32,
    left_text_x: f32,
    left_text_w: f32,
    right_text_x: f32,
    right_text_w: f32,
    line_start_y: f32,
    line_step: f32,
    num_lines: usize,
}

fn diary_layout_metrics(logical_w: u32, logical_h: u32) -> DiaryLayoutMetrics {
    let (lw_u, lh_u) = clamp_diary_size(logical_w, logical_h);
    let lw = lw_u as f32;
    let lh = lh_u as f32;
    let spine = (lw * 0.5).round();
    let page_h = (lh - 54.0).max(200.0);
    let left_text_x = 58.0;
    let right_text_x = spine + 34.0;
    let left_text_w = (spine - 78.0).max(140.0);
    let right_text_w = (lw - 44.0 - right_text_x).max(140.0);
    let line_start_y = 92.0;
    let avail_h = (page_h - (line_start_y - 20.0) - 10.0).max(120.0);
    let line_step = (avail_h / 12.0).clamp(22.0, 38.0);
    let num_lines = ((avail_h / line_step).floor() as usize).clamp(6, 16);
    DiaryLayoutMetrics {
        lw,
        lh,
        spine,
        page_h,
        left_text_x,
        left_text_w,
        right_text_x,
        right_text_w,
        line_start_y,
        line_step,
        num_lines,
    }
}

/// Dynamic hit-test rect for the top-right close button `(x, y, w, h)` in logical coords.
pub fn diary_close_rect(logical_w: u32, _logical_h: u32) -> (f32, f32, f32, f32) {
    let (lw, _) = clamp_diary_size(logical_w, DIARY_LOGICAL_H);
    ((lw as f32 - 52.0).max(200.0), 26.0, 26.0, 26.0)
}

/// Dynamic hit-test rect for the bottom-right corner resize grip `(x, y, w, h)` in logical coords.
pub fn diary_resize_grip_rect(logical_w: u32, logical_h: u32) -> (f32, f32, f32, f32) {
    let (lw, lh) = clamp_diary_size(logical_w, logical_h);
    (lw as f32 - 44.0, lh as f32 - 44.0, 34.0, 34.0)
}

/// Dynamic hit-test rect for the right-page `[MD]` Markdown copy button `(x, y, w, h)`.
pub fn diary_md_copy_rect(logical_w: u32, _logical_h: u32) -> (f32, f32, f32, f32) {
    let (lw, _) = clamp_diary_size(logical_w, DIARY_LOGICAL_H);
    let right_edge = lw as f32 - 42.0;
    (right_edge - 44.0, 65.0, 44.0, 22.0)
}

/// Dynamic hit-test rect for the right-page `[▶]` (newer history) button `(x, y, w, h)`.
pub fn diary_hist_next_rect(logical_w: u32, logical_h: u32) -> (f32, f32, f32, f32) {
    let (md_x, _, _, _) = diary_md_copy_rect(logical_w, logical_h);
    (md_x - 28.0, 65.0, 22.0, 22.0)
}

/// Dynamic hit-test rect for the right-page `[◀]` (older history) button `(x, y, w, h)`.
pub fn diary_hist_prev_rect(logical_w: u32, logical_h: u32) -> (f32, f32, f32, f32) {
    let (next_x, _, _, _) = diary_hist_next_rect(logical_w, logical_h);
    (next_x - 56.0, 65.0, 22.0, 22.0)
}

/// Returns the 1-based task index if `(lx, ly)` hits a rendered task row on the left page.
pub fn diary_left_row_at_point(
    logical_w: u32,
    logical_h: u32,
    lx: f64,
    ly: f64,
    task_count: usize,
) -> Option<usize> {
    if task_count == 0 {
        return None;
    }
    let m = diary_layout_metrics(logical_w, logical_h);
    let max_visible = m.num_lines.saturating_sub(1).clamp(5, 12).min(task_count);
    if lx < (m.left_text_x - 4.0) as f64 || lx > (m.left_text_x + m.left_text_w + 4.0) as f64 {
        return None;
    }
    if ly < m.line_start_y as f64 {
        return None;
    }
    let rel_y = (ly as f32) - m.line_start_y;
    let row_idx = (rel_y / m.line_step).floor() as usize;
    if row_idx < max_visible {
        Some(row_idx + 1)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiaryTaskStatus {
    Pending,
    Running,
    Done,
    Failed,
}

impl DiaryTaskStatus {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "running" | "in_progress" | "active" | "実行中" | "진행중" | "실행중" => {
                DiaryTaskStatus::Running
            }
            "done" | "completed" | "pass" | "ok" | "完了" | "완료" => DiaryTaskStatus::Done,
            "failed" | "error" | "fail" | "失敗" | "실패" => DiaryTaskStatus::Failed,
            _ => DiaryTaskStatus::Pending,
        }
    }

    pub fn checkbox(self) -> &'static str {
        match self {
            DiaryTaskStatus::Pending => "[ ]",
            DiaryTaskStatus::Running => "[▶]",
            DiaryTaskStatus::Done => "[✓]",
            DiaryTaskStatus::Failed => "[×]",
        }
    }

    pub fn ink_color(self) -> [u8; 4] {
        match self {
            DiaryTaskStatus::Pending => [95, 86, 78, 255],
            DiaryTaskStatus::Running => [176, 98, 18, 255],
            DiaryTaskStatus::Done => [42, 118, 68, 255],
            DiaryTaskStatus::Failed => [178, 48, 48, 255],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiaryTask {
    pub index: usize,
    pub title: String,
    pub status: DiaryTaskStatus,
    pub result: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskDiary {
    pub title: String,
    pub updated_at: String,
    pub tasks: Vec<DiaryTask>,
    #[serde(default)]
    pub selected_task: Option<usize>,
}

impl Default for TaskDiary {
    fn default() -> Self {
        Self {
            title: "Task Diary".to_string(),
            updated_at: Local::now().format("%Y-%m-%d %H:%M").to_string(),
            tasks: Vec::new(),
            selected_task: None,
        }
    }
}

impl TaskDiary {
    pub fn completed_count(&self) -> usize {
        self.tasks
            .iter()
            .filter(|t| t.status == DiaryTaskStatus::Done)
            .count()
    }

    pub fn progress_percent(&self) -> u32 {
        if self.tasks.is_empty() {
            return 0;
        }
        ((self.completed_count() as f64 / self.tasks.len() as f64) * 100.0).round() as u32
    }

    pub fn progress_bar(&self) -> String {
        format_progress_bar(self.completed_count(), self.tasks.len(), 10)
    }
}

/// Format a `TaskDiary` as clean GitHub-Flavored Markdown (ready for Obsidian, Zenn, PRs, or clipboard).
pub fn format_diary_markdown(diary: &TaskDiary) -> String {
    let mut out = format!(
        "# 📓 {} ({})\n\nProgress: {}\n",
        diary.title,
        diary.updated_at,
        diary.progress_bar()
    );
    if diary.tasks.is_empty() {
        out.push_str("\n- *(No tasks recorded)*\n");
        return out;
    }
    out.push('\n');
    for t in &diary.tasks {
        let mark = if t.status == DiaryTaskStatus::Done {
            "x"
        } else {
            " "
        };
        let tag = match t.status {
            DiaryTaskStatus::Running => " *(running)*",
            DiaryTaskStatus::Failed => " *(failed)*",
            _ => "",
        };
        if t.result.trim().is_empty() {
            out.push_str(&format!("- [{mark}] **{}. {}**{tag}\n", t.index, t.title));
        } else {
            out.push_str(&format!(
                "- [{mark}] **{}. {}**{tag} — {}\n",
                t.index,
                t.title,
                t.result.trim()
            ));
        }
    }
    out
}

/// Load persisted task diary history from `<dir>/diary_history.json` (newest first, up to 20 entries).
pub fn load_diary_history_from(dir: &Path) -> Vec<TaskDiary> {
    let path = dir.join("diary_history.json");
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let mut items: Vec<TaskDiary> = serde_json::from_str(&raw).unwrap_or_default();
    items.retain(|d| !d.tasks.is_empty());
    items.truncate(MAX_DIARY_HISTORY);
    items
}

/// Atomically persist task diary history into `<dir>/diary_history.json`.
pub fn save_diary_history_to(dir: &Path, history: &[TaskDiary]) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("create diary dir failed: {e}"))?;
    let trimmed: Vec<&TaskDiary> = history
        .iter()
        .filter(|d| !d.tasks.is_empty())
        .take(MAX_DIARY_HISTORY)
        .collect();
    let payload = serde_json::to_string_pretty(&trimmed)
        .map_err(|e| format!("serialize diary history failed: {e}"))?;
    let dst_path = dir.join("diary_history.json");
    if fs::read(&dst_path).ok().as_deref() == Some(payload.as_bytes()) {
        return Ok(());
    }
    let tmp_path = dir.join("diary_history.json.tmp");
    fs::write(&tmp_path, payload).map_err(|e| format!("write diary tmp failed: {e}"))?;
    if fs::rename(&tmp_path, &dst_path).is_err() {
        // Windows `fs::rename` fails when destination exists; remove & retry cleanly.
        let _ = fs::remove_file(&dst_path);
        fs::rename(&tmp_path, &dst_path)
            .map_err(|e| format!("commit diary history failed: {e}"))?;
    }
    Ok(())
}

/// Format a character progress bar where `□` gradually fills with `■`, e.g. `■■■■■□□□□□ 50% (2/4)`.
pub fn format_progress_bar(done: usize, total: usize, width: usize) -> String {
    let w = width.clamp(4, 24);
    if total == 0 {
        return format!("{} 0% (0/0)", "□".repeat(w));
    }
    let clamped_done = done.min(total);
    let filled = ((clamped_done as f64 / total as f64) * (w as f64)).round() as usize;
    let filled = filled.min(w);
    let empty = w - filled;
    let pct = ((clamped_done as f64 / total as f64) * 100.0).round() as u32;
    format!(
        "{}{} {}% ({}/{})",
        "■".repeat(filled),
        "□".repeat(empty),
        pct,
        clamped_done,
        total
    )
}

type DiaryChangeCallback = Arc<dyn Fn(bool) + Send + Sync>;

#[derive(Default)]
struct DiaryRuntimeState {
    active: TaskDiary,
    history: Vec<TaskDiary>,
    viewing_history_idx: usize,
    storage_dir: Option<PathBuf>,
}

impl DiaryRuntimeState {
    fn displayed(&self) -> TaskDiary {
        if self.viewing_history_idx > 0 {
            if let Some(h) = self.history.get(self.viewing_history_idx) {
                return h.clone();
            }
        }
        if !self.active.tasks.is_empty() {
            self.active.clone()
        } else if let Some(first) = self.history.first() {
            first.clone()
        } else {
            self.active.clone()
        }
    }

    fn sync_active_into_history(&mut self) {
        if self.active.tasks.is_empty() {
            return;
        }
        if let Some(first) = self.history.first_mut() {
            if first.title == self.active.title && first.tasks.len() == self.active.tasks.len() {
                *first = self.active.clone();
            } else {
                self.history.insert(0, self.active.clone());
            }
        } else {
            self.history.push(self.active.clone());
        }
        self.history.truncate(MAX_DIARY_HISTORY);
        self.viewing_history_idx = 0;
        if let Some(ref dir) = self.storage_dir {
            let _ = save_diary_history_to(dir, &self.history);
        }
    }
}

fn global_diary_slot() -> &'static Mutex<DiaryRuntimeState> {
    static SLOT: OnceLock<Mutex<DiaryRuntimeState>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(DiaryRuntimeState::default()))
}

/// Configure persistent storage directory (`~/.nanikaai`) and load saved diary history.
pub fn set_diary_storage_dir(dir: PathBuf) {
    let loaded = load_diary_history_from(&dir);
    let mut guard = global_diary_slot().lock().unwrap_or_else(|e| e.into_inner());
    guard.storage_dir = Some(dir);
    if !loaded.is_empty() {
        guard.history = loaded;
        if guard.active.tasks.is_empty() {
            if let Some(first) = guard.history.first() {
                guard.active = first.clone();
            }
        }
    }
}

fn global_callback_slot() -> &'static Mutex<Option<DiaryChangeCallback>> {
    static CB: OnceLock<Mutex<Option<DiaryChangeCallback>>> = OnceLock::new();
    CB.get_or_init(|| Mutex::new(None))
}

/// Register a UI notification callback invoked whenever the diary is updated (`open_window: bool`).
pub fn set_diary_change_callback(cb: DiaryChangeCallback) {
    if let Ok(mut guard) = global_callback_slot().lock() {
        *guard = Some(cb);
    }
}

fn notify_diary_changed(open_window: bool) {
    let cb = global_callback_slot()
        .lock()
        .ok()
        .and_then(|g| g.clone());
    if let Some(f) = cb {
        f(open_window);
    }
}

/// Snapshot currently displayed diary state (active or selected history page).
pub fn current_diary() -> TaskDiary {
    global_diary_slot()
        .lock()
        .map(|st| st.displayed())
        .unwrap_or_default()
}

/// Returns `(current_1based_position, total_history_entries)` for the history pager.
pub fn diary_history_position() -> (usize, usize) {
    let guard = global_diary_slot().lock().unwrap_or_else(|e| e.into_inner());
    let total = guard.history.len();
    if total == 0 {
        (0, 0)
    } else {
        ((guard.viewing_history_idx.min(total - 1)) + 1, total)
    }
}

/// Snapshot all persisted diary history entries (newest first, max 20).
pub fn diary_history_snapshot() -> Vec<TaskDiary> {
    global_diary_slot()
        .lock()
        .map(|st| st.history.clone())
        .unwrap_or_default()
}

/// Switch displayed diary to a 0-based history index (`0` = latest).
pub fn select_diary_history(index: usize) -> Option<TaskDiary> {
    let selected = {
        let mut guard = global_diary_slot().lock().unwrap_or_else(|e| e.into_inner());
        if index >= guard.history.len() {
            return None;
        }
        guard.viewing_history_idx = index;
        guard.displayed()
    };
    notify_diary_changed(false);
    Some(selected)
}

/// Step through diary history (`+1` = older entry, `-1` = newer entry).
pub fn step_diary_history(delta: isize) -> Option<TaskDiary> {
    let selected = {
        let mut guard = global_diary_slot().lock().unwrap_or_else(|e| e.into_inner());
        if guard.history.is_empty() {
            return None;
        }
        let max_idx = (guard.history.len() - 1) as isize;
        let next_idx = (guard.viewing_history_idx as isize + delta).clamp(0, max_idx) as usize;
        if next_idx == guard.viewing_history_idx {
            return None;
        }
        guard.viewing_history_idx = next_idx;
        guard.displayed()
    };
    notify_diary_changed(false);
    Some(selected)
}

/// Focus (or toggle off if already selected) a 1-based task row on the displayed diary for right-page full detail view.
pub fn select_diary_task(task_index: Option<usize>) -> TaskDiary {
    let updated = {
        let mut guard = global_diary_slot().lock().unwrap_or_else(|e| e.into_inner());
        let apply = |d: &mut TaskDiary| {
            d.selected_task = match task_index {
                Some(idx) if idx >= 1 && idx <= d.tasks.len() => {
                    if d.selected_task == Some(idx) {
                        None
                    } else {
                        Some(idx)
                    }
                }
                _ => None,
            };
        };
        if guard.viewing_history_idx > 0 {
            let idx = guard.viewing_history_idx;
            if let Some(h) = guard.history.get_mut(idx) {
                apply(h);
            }
        } else {
            apply(&mut guard.active);
            let active_title = guard.active.title.clone();
            let active_len = guard.active.tasks.len();
            let active_sel = guard.active.selected_task;
            if let Some(first) = guard.history.first_mut() {
                if first.title == active_title && first.tasks.len() == active_len {
                    first.selected_task = active_sel;
                }
            }
        }
        guard.displayed()
    };
    notify_diary_changed(false);
    updated
}

/// Initialize a new multi-task plan in the diary, archive the previous run, and open the Diary window.
pub fn plan_diary_tasks(title: &str, task_titles: &[String]) -> TaskDiary {
    let now = Local::now().format("%Y-%m-%d %H:%M").to_string();
    let clean_title = if title.trim().is_empty() {
        "Task Diary".to_string()
    } else {
        title.trim().chars().take(48).collect()
    };
    let tasks: Vec<DiaryTask> = task_titles
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .take(12)
        .enumerate()
        .map(|(i, t)| DiaryTask {
            index: i + 1,
            title: t.chars().take(60).collect(),
            status: DiaryTaskStatus::Pending,
            result: String::new(),
        })
        .collect();
    let next = TaskDiary {
        title: clean_title,
        updated_at: now,
        tasks,
        selected_task: None,
    };
    {
        let mut guard = global_diary_slot().lock().unwrap_or_else(|e| e.into_inner());
        guard.active = next.clone();
        if !next.tasks.is_empty() {
            guard.history.insert(0, next.clone());
            guard.history.truncate(MAX_DIARY_HISTORY);
            guard.viewing_history_idx = 0;
            if let Some(ref dir) = guard.storage_dir {
                let _ = save_diary_history_to(dir, &guard.history);
            }
        }
    }
    notify_diary_changed(true);
    next
}

/// Update an existing 1-based task's status and execution result (appends a new task if index > len).
pub fn update_diary_task(
    task_index: usize,
    status: DiaryTaskStatus,
    result: &str,
    fallback_title: Option<&str>,
) -> TaskDiary {
    let now = Local::now().format("%Y-%m-%d %H:%M").to_string();
    let updated = {
        let mut guard = global_diary_slot().lock().unwrap_or_else(|e| e.into_inner());
        guard.active.updated_at = now;
        let clean_res: String = result.trim().chars().take(240).collect();
        if task_index >= 1 && task_index <= guard.active.tasks.len() {
            let t = &mut guard.active.tasks[task_index - 1];
            t.status = status;
            if !clean_res.is_empty() {
                t.result = clean_res;
            }
        } else if guard.active.tasks.len() < 12 {
            let idx = guard.active.tasks.len() + 1;
            let title = fallback_title
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Task")
                .chars()
                .take(60)
                .collect();
            guard.active.tasks.push(DiaryTask {
                index: idx,
                title,
                status,
                result: clean_res,
            });
        }
        guard.sync_active_into_history();
        guard.active.clone()
    };
    notify_diary_changed(true);
    updated
}

/// Clear active diary entries (retains persisted past history unless cleared separately).
pub fn clear_diary() -> TaskDiary {
    let next = TaskDiary::default();
    {
        let mut guard = global_diary_slot().lock().unwrap_or_else(|e| e.into_inner());
        guard.active = next.clone();
        guard.viewing_history_idx = 0;
        guard.history.clear();
        if let Some(ref dir) = guard.storage_dir {
            let _ = save_diary_history_to(dir, &guard.history);
        }
    }
    notify_diary_changed(false);
    next
}

// ---------------------------------------------------------------------------
// Illustrated Open-Book Paper Diary Renderer (100% Safe Rust, HiDPI RGBA)
// ---------------------------------------------------------------------------

fn fill_rect(buf: &mut [u8], w: u32, h: u32, x: i32, y: i32, rw: i32, rh: i32, c: [u8; 4]) {
    if rw <= 0 || rh <= 0 || c[3] == 0 {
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
    if c[3] == 255 {
        for py in y0..y1 {
            let s = (py as usize) * row_stride + (x0 as usize) * 4;
            let e = (py as usize) * row_stride + (x1 as usize) * 4;
            if e > buf.len() {
                break;
            }
            for pix in buf[s..e].chunks_exact_mut(4) {
                pix.copy_from_slice(&c);
            }
        }
        return;
    }
    let sa = c[3] as u32;
    let inv = 255 - sa;
    let sr = c[0] as u32 * sa;
    let sg = c[1] as u32 * sa;
    let sb = c[2] as u32 * sa;
    for py in y0..y1 {
        let s = (py as usize) * row_stride + (x0 as usize) * 4;
        let e = (py as usize) * row_stride + (x1 as usize) * 4;
        if e > buf.len() {
            break;
        }
        for pix in buf[s..e].chunks_exact_mut(4) {
            let da = pix[3] as u32;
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

fn fill_rounded_rect(
    buf: &mut [u8],
    w: u32,
    h: u32,
    x: i32,
    y: i32,
    rw: i32,
    rh: i32,
    radius: i32,
    c: [u8; 4],
) {
    if rw <= 0 || rh <= 0 || c[3] == 0 {
        return;
    }
    let r = radius.min(rw / 2).min(rh / 2).max(0);
    if r == 0 {
        fill_rect(buf, w, h, x, y, rw, rh, c);
        return;
    }
    let mid_h = rh - 2 * r;
    if mid_h > 0 {
        fill_rect(buf, w, h, x, y + r, rw, mid_h, c);
    }
    let r2 = (r as i64) * (r as i64);
    for dy_i in 0..r {
        let dy = (r - dy_i) as i64;
        let rem = (r2 - dy * dy).max(0) as f64;
        let dx = (rem.sqrt().floor() as i32).min(r);
        let inset = (r - dx).max(0);
        let span_w = rw - 2 * inset;
        if span_w > 0 {
            fill_rect(buf, w, h, x + inset, y + dy_i, span_w, 1, c);
            fill_rect(buf, w, h, x + inset, y + rh - 1 - dy_i, span_w, 1, c);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn fill_rounded_rect_excluding(
    buf: &mut [u8],
    w: u32,
    h: u32,
    x: i32,
    y: i32,
    rw: i32,
    rh: i32,
    radius: i32,
    c: [u8; 4],
    excl: (i32, i32, i32, i32),
) {
    if rw <= 0 || rh <= 0 || c[3] == 0 {
        return;
    }
    let (ex0, ey0, ex1, ey1) = excl;
    if ex0 >= ex1 || ey0 >= ey1 {
        fill_rounded_rect(buf, w, h, x, y, rw, rh, radius, c);
        return;
    }
    let fill_span_excl = |dst: &mut [u8], sx: i32, sy: i32, sw: i32, sh: i32| {
        if sw <= 0 || sh <= 0 {
            return;
        }
        let sx1 = sx + sw;
        let sy1 = sy + sh;
        if sx1 <= ex0 || sx >= ex1 || sy1 <= ey0 || sy >= ey1 {
            fill_rect(dst, w, h, sx, sy, sw, sh, c);
            return;
        }
        if sy < ey0 {
            fill_rect(dst, w, h, sx, sy, sw, ey0 - sy, c);
        }
        if sy1 > ey1 {
            fill_rect(dst, w, h, sx, ey1, sw, sy1 - ey1, c);
        }
        let my0 = sy.max(ey0);
        let my1 = sy1.min(ey1);
        if my1 > my0 {
            if sx < ex0 {
                fill_rect(dst, w, h, sx, my0, ex0 - sx, my1 - my0, c);
            }
            if sx1 > ex1 {
                fill_rect(dst, w, h, ex1, my0, sx1 - ex1, my1 - my0, c);
            }
        }
    };
    let r = radius.min(rw / 2).min(rh / 2).max(0);
    if r == 0 {
        fill_span_excl(buf, x, y, rw, rh);
        return;
    }
    let mid_h = rh - 2 * r;
    if mid_h > 0 {
        fill_span_excl(buf, x, y + r, rw, mid_h);
    }
    let r2 = (r as i64) * (r as i64);
    for dy_i in 0..r {
        let dy = (r - dy_i) as i64;
        let rem = (r2 - dy * dy).max(0) as f64;
        let dx = (rem.sqrt().floor() as i32).min(r);
        let inset = (r - dx).max(0);
        let span_w = rw - 2 * inset;
        if span_w > 0 {
            fill_span_excl(buf, x + inset, y + dy_i, span_w, 1);
            fill_span_excl(buf, x + inset, y + rh - 1 - dy_i, span_w, 1);
        }
    }
}

fn draw_text_line(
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

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Wrap text into at most `max_lines` lines with weighted CJK/ASCII column budget (CJK = 2 cols, ASCII = 1 col).
fn wrap_text_lines(text: &str, max_cols: usize, max_lines: usize) -> Vec<String> {
    let budget = max_cols.max(12);
    let limit = max_lines.max(1);
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut cur_cols = 0usize;

    for raw_line in text.lines() {
        for ch in raw_line.chars() {
            let cw = if ch.is_ascii() { 1 } else { 2 };
            if cur_cols + cw > budget && !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
                cur_cols = 0;
                if lines.len() >= limit {
                    if let Some(last) = lines.last_mut() {
                        if last.chars().count() > 1 {
                            last.pop();
                            last.push('…');
                        }
                    }
                    return lines;
                }
            }
            cur.push(ch);
            cur_cols += cw;
        }
        if !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
            cur_cols = 0;
            if lines.len() >= limit {
                return lines;
            }
        }
    }
    if lines.is_empty() && !text.trim().is_empty() {
        lines.push(text.trim().to_string());
    }
    lines
}

/// Render an illustrated two-page open paper diary at default size (`720x470`).
pub fn render_diary_canvas(
    diary: &TaskDiary,
    text_renderer: &mut TextRenderer,
    scale: f32,
    lang: UiLang,
) -> RgbaBitmap {
    render_diary_canvas_sized(
        diary,
        text_renderer,
        DIARY_LOGICAL_W,
        DIARY_LOGICAL_H,
        scale,
        lang,
    )
}

/// Render an illustrated two-page open paper diary at arbitrary logical dimensions `(logical_w, logical_h)`:
/// - Hardcover leather border + stacked paper edges + center spine shadow + bookmark ribbon
/// - Ruled notebook lines on both pages + bottom-right corner resize grip
/// - Left page: Task list with checkboxes (`[ ]`/`[▶]`/`[✓]`/`[✗]`) & `■`/`□` progress bar (clickable rows)
/// - Right page: Compact history pager (`◀ 1/N ▶`), `[MD]` copy button, per-task execution results, and focused detail card
pub fn render_diary_canvas_sized(
    diary: &TaskDiary,
    text_renderer: &mut TextRenderer,
    logical_w: u32,
    logical_h: u32,
    scale: f32,
    lang: UiLang,
) -> RgbaBitmap {
    let (hpos, htot) = diary_history_position();
    render_diary_canvas_with_state(
        diary,
        text_renderer,
        logical_w,
        logical_h,
        scale,
        lang,
        hpos,
        htot,
        false,
    )
}

/// Render the two-page open paper diary with explicit history pager state and `[MD]` copy feedback flag.
#[allow(clippy::too_many_arguments)]
pub fn render_diary_canvas_with_state(
    diary: &TaskDiary,
    text_renderer: &mut TextRenderer,
    logical_w: u32,
    logical_h: u32,
    scale: f32,
    lang: UiLang,
    hist_pos: usize,
    hist_total: usize,
    md_copied: bool,
) -> RgbaBitmap {
    let mut canvas = RgbaBitmap {
        width: 0,
        height: 0,
        data: Vec::new(),
    };
    render_diary_into(
        &mut canvas,
        diary,
        text_renderer,
        logical_w,
        logical_h,
        scale,
        lang,
        hist_pos,
        hist_total,
        md_copied,
    );
    canvas
}

/// Render the two-page open paper diary directly into a reusable `RgbaBitmap` buffer
/// (zero per-redraw MB-scale heap reallocations).
#[allow(clippy::too_many_arguments)]
pub fn render_diary_into(
    out_canvas: &mut RgbaBitmap,
    diary: &TaskDiary,
    text_renderer: &mut TextRenderer,
    logical_w: u32,
    logical_h: u32,
    scale: f32,
    lang: UiLang,
    hist_pos: usize,
    hist_total: usize,
    md_copied: bool,
) {
    let (lw_u, lh_u) = clamp_diary_size(logical_w, logical_h);
    let m = diary_layout_metrics(lw_u, lh_u);
    let lw = m.lw;
    let lh = m.lh;
    let s = scale.clamp(1.0, 3.0);
    let sc = |v: f32| -> i32 { (v * s).round() as i32 };
    let w = (lw * s).round() as u32;
    let h = (lh * s).round() as u32;
    out_canvas.reset_transparent(w, h);
    let mut rgba = std::mem::take(&mut out_canvas.data);

    let cover_w = lw - 20.0;
    let cover_h = lh - 22.0;
    let spine = m.spine;
    let page_h = m.page_h;
    let left_page_w = (spine - 28.0).max(180.0);
    let right_page_w = (lw - 28.0 - spine).max(180.0);
    let left_rule_x = 42.0;
    let left_rule_w = (spine - 60.0).max(140.0);
    let right_rule_x = spine + 18.0;
    let right_rule_w = (lw - 42.0 - right_rule_x).max(140.0);
    let left_margin_x = 54.0;
    let right_margin_x = spine + 30.0;
    let left_text_x = m.left_text_x;
    let right_text_x = m.right_text_x;
    let left_text_w = m.left_text_w;
    let right_text_w = m.right_text_w;

    // 1. Soft outer drop shadow (skip opaque leather cover core overwritten in Step 2)
    let excl_cover = (
        sc(10.0 + 14.0),
        sc(10.0 + 14.0),
        sc(10.0 + cover_w - 14.0),
        sc(10.0 + cover_h - 14.0),
    );
    for i in (1..=6).rev() {
        let pad = i as f32 * 2.0;
        let alpha = (18 - i * 2).max(2) as u8;
        fill_rounded_rect_excluding(
            &mut rgba,
            w,
            h,
            sc(10.0 - pad * 0.4),
            sc(14.0 - pad * 0.2),
            sc(cover_w + pad * 0.8),
            sc((cover_h - 2.0) + pad * 0.8),
            sc(16.0),
            [28, 20, 14, alpha],
            excl_cover,
        );
    }

    // 2. Hardcover warm chestnut leather book cover + stitched inner frame
    fill_rounded_rect(
        &mut rgba,
        w,
        h,
        sc(10.0),
        sc(10.0),
        sc(cover_w),
        sc(cover_h),
        sc(14.0),
        [106, 72, 54, 255],
    );
    fill_rounded_rect(
        &mut rgba,
        w,
        h,
        sc(14.0),
        sc(14.0),
        sc(cover_w - 8.0),
        sc(cover_h - 8.0),
        sc(11.0),
        [136, 95, 70, 255],
    );
    fill_rounded_rect(
        &mut rgba,
        w,
        h,
        sc(17.0),
        sc(17.0),
        sc(cover_w - 14.0),
        sc(cover_h - 14.0),
        sc(9.0),
        [114, 78, 58, 255],
    );

    // 3. Stacked paper edges (3D thickness along outer left/right/bottom)
    fill_rounded_rect(
        &mut rgba,
        w,
        h,
        sc(22.0),
        sc(22.0),
        sc(lw - 44.0),
        sc(lh - 46.0),
        sc(6.0),
        [218, 207, 188, 255],
    );
    fill_rounded_rect(
        &mut rgba,
        w,
        h,
        sc(25.0),
        sc(21.0),
        sc(lw - 50.0),
        sc(lh - 50.0),
        sc(5.0),
        [235, 226, 209, 255],
    );

    // 4. Open two-page cream paper spread
    // Left page
    fill_rounded_rect(
        &mut rgba,
        w,
        h,
        sc(28.0),
        sc(20.0),
        sc(left_page_w),
        sc(page_h),
        sc(4.0),
        [252, 247, 236, 255],
    );
    // Right page
    fill_rounded_rect(
        &mut rgba,
        w,
        h,
        sc(spine),
        sc(20.0),
        sc(right_page_w),
        sc(page_h),
        sc(4.0),
        [250, 244, 232, 255],
    );

    // 5. Center spine crease & realistic page-gutter shading
    let spine_x = sc(spine);
    let shade_span = sc(24.0).max(6);
    for dx in -shade_span..=shade_span {
        let dist = (dx.abs() as f32) / (shade_span as f32);
        let alpha = ((1.0 - dist).powf(2.2) * 58.0).round() as u8;
        fill_rect(
            &mut rgba,
            w,
            h,
            spine_x + dx,
            sc(20.0),
            1,
            sc(page_h),
            [92, 74, 58, alpha],
        );
    }
    // Crisp center binding line
    fill_rect(
        &mut rgba,
        w,
        h,
        spine_x,
        sc(20.0),
        sc(1.5).max(1),
        sc(page_h),
        [128, 106, 86, 175],
    );

    // 6. Cute coral-red bookmark ribbon at top center & peeking at bottom
    fill_rect(
        &mut rgba,
        w,
        h,
        sc(spine - 6.0),
        sc(10.0),
        sc(12.0),
        sc(26.0),
        [204, 72, 72, 255],
    );
    fill_rect(
        &mut rgba,
        w,
        h,
        sc(spine - 6.0),
        sc(lh - 34.0),
        sc(12.0),
        sc(24.0),
        [204, 72, 72, 255],
    );
    // Ribbon notch at bottom
    fill_rect(
        &mut rgba,
        w,
        h,
        sc(spine - 2.0),
        sc(lh - 16.0),
        sc(4.0),
        sc(6.0),
        [106, 72, 54, 255],
    );

    // 7. Horizontal ruled notebook lines on BOTH pages + subtle coral margin line
    let line_start_y = m.line_start_y;
    let line_step = m.line_step;
    let num_lines = m.num_lines;
    for i in 0..num_lines {
        let y = sc(line_start_y + i as f32 * line_step);
        // Left page ruled line
        fill_rect(
            &mut rgba,
            w,
            h,
            sc(left_rule_x),
            y,
            sc(left_rule_w),
            sc(1.0).max(1),
            [186, 206, 222, 165],
        );
        // Right page ruled line
        fill_rect(
            &mut rgba,
            w,
            h,
            sc(right_rule_x),
            y,
            sc(right_rule_w),
            sc(1.0).max(1),
            [186, 206, 222, 165],
        );
    }
    // Header double rule on both pages
    fill_rect(
        &mut rgba,
        w,
        h,
        sc(left_rule_x),
        sc(62.0),
        sc(left_rule_w),
        sc(1.5).max(1),
        [182, 152, 128, 190],
    );
    fill_rect(
        &mut rgba,
        w,
        h,
        sc(right_rule_x),
        sc(62.0),
        sc(right_rule_w),
        sc(1.5).max(1),
        [182, 152, 128, 190],
    );
    // Vertical pink margin line on left & right pages
    fill_rect(
        &mut rgba,
        w,
        h,
        sc(left_margin_x),
        sc(24.0),
        sc(1.0).max(1),
        sc(page_h - 10.0),
        [228, 162, 162, 130],
    );
    fill_rect(
        &mut rgba,
        w,
        h,
        sc(right_margin_x),
        sc(24.0),
        sc(1.0).max(1),
        sc(page_h - 10.0),
        [228, 162, 162, 130],
    );

    // 8. Close (`×`) button on top-right corner of right page
    let (cx, cy, cw, ch) = diary_close_rect(lw_u, lh_u);
    fill_rounded_rect(
        &mut rgba,
        w,
        h,
        sc(cx),
        sc(cy),
        sc(cw),
        sc(ch),
        sc(6.0),
        [232, 218, 200, 235],
    );

    // 8b. Bottom-right diagonal resize grip (3 subtle sepia hatch lines)
    let grip_br_x = lw - 32.0;
    let grip_br_y = lh - 38.0;
    for g in 0..3 {
        let len = 5.0 + g as f32 * 4.5;
        let steps = (len * s * 1.4).round().max(4.0) as i32;
        for st in 0..=steps {
            let t = st as f32 / steps as f32;
            let px = sc(grip_br_x - len * t);
            let py = sc(grip_br_y - len * (1.0 - t));
            fill_rect(&mut rgba, w, h, px, py, sc(1.4).max(1), sc(1.4).max(1), [152, 124, 98, 195]);
        }
    }

    let mut canvas = RgbaBitmap {
        width: w,
        height: h,
        data: rgba,
    };

    // Localized headers
    let (left_hdr, right_hdr, empty_left, empty_right) = match lang {
        UiLang::Ko => (
            "태스크 일람",
            "실행 결과",
            "진행 중인 다중 태스크가 없습니다.",
            "태스크가 실행되면 결과가 기록됩니다.",
        ),
        UiLang::Ja => (
            "タスク一覧",
            "実行結果",
            "実行中のマルチタスクはありません。",
            "タスクを実行すると結果が記録されます。",
        ),
        UiLang::En => (
            "Task List",
            "Execution Results",
            "No active multi-step tasks yet.",
            "Results appear here as tasks run.",
        ),
    };

    let font_boost = (lw / DIARY_LOGICAL_W as f32).clamp(0.90, 1.18);
    let title_max_chars = ((left_text_w / (12.8 * font_boost)).floor() as usize).clamp(12, 48);
    let task_max_chars = ((left_text_w / (12.4 * font_boost)).floor() as usize).clamp(14, 52);
    let result_max_chars = ((right_text_w / (11.6 * font_boost)).floor() as usize).clamp(16, 56);

    // Left page header: Diary title & left section label
    let title_disp = truncate_chars(&diary.title, title_max_chars);
    draw_text_line(
        &mut canvas,
        text_renderer,
        &format!("📓 {left_hdr} · {title_disp}"),
        sc(left_text_x),
        sc(32.0),
        left_text_w * s,
        14.0 * font_boost * s,
        [68, 46, 34, 255],
    );

    // Right page header: Execution Results + timestamp + close glyph
    let right_hdr_w = (cx - right_text_x - 8.0).max(120.0);
    draw_text_line(
        &mut canvas,
        text_renderer,
        &format!("📝 {right_hdr}  {}", diary.updated_at),
        sc(right_text_x),
        sc(32.0),
        right_hdr_w * s,
        13.5 * font_boost * s,
        [68, 46, 34, 255],
    );
    draw_text_line(
        &mut canvas,
        text_renderer,
        "×",
        sc(cx + 7.0),
        sc(cy + 2.0),
        20.0 * s,
        16.0 * s,
        [110, 74, 56, 255],
    );

    // Progress bar row on Left page (directly under header line, using ■ and □)
    let bar_str = diary.progress_bar();
    draw_text_line(
        &mut canvas,
        text_renderer,
        &bar_str,
        sc(left_text_x),
        sc(68.0),
        left_text_w * s,
        13.0 * font_boost * s,
        [46, 98, 72, 255],
    );

    // Right page sub-summary + compact toolbar buttons ([◀] 1/N [▶] [MD])
    let done_n = diary.completed_count();
    let total_n = diary.tasks.len();
    let right_sub = match lang {
        UiLang::Ko => format!("완료 {done_n}/{total_n}"),
        UiLang::Ja => format!("完了 {done_n}/{total_n}"),
        UiLang::En => format!("Done {done_n}/{total_n}"),
    };
    let (px, py, pw, ph) = diary_hist_prev_rect(lw_u, lh_u);
    let (nx, ny, nw, nh) = diary_hist_next_rect(lw_u, lh_u);
    let (mx, my, mw, mh) = diary_md_copy_rect(lw_u, lh_u);
    let sub_max_w = (px - right_text_x - 6.0).max(60.0);
    draw_text_line(
        &mut canvas,
        text_renderer,
        &right_sub,
        sc(right_text_x),
        sc(68.0),
        sub_max_w * s,
        12.0 * font_boost * s,
        [110, 92, 76, 255],
    );

    // Draw [◀] (older), pager label, [▶] (newer), and [MD] buttons
    let can_prev = hist_total > 1 && hist_pos < hist_total;
    let can_next = hist_total > 1 && hist_pos > 1;
    let prev_bg = if can_prev {
        [232, 218, 200, 240]
    } else {
        [242, 234, 222, 185]
    };
    let next_bg = if can_next {
        [232, 218, 200, 240]
    } else {
        [242, 234, 222, 185]
    };
    fill_rounded_rect(
        &mut canvas.data,
        w,
        h,
        sc(px),
        sc(py),
        sc(pw),
        sc(ph),
        sc(5.0),
        prev_bg,
    );
    draw_text_line(
        &mut canvas,
        text_renderer,
        "◀",
        sc(px + 5.0),
        sc(py + 3.0),
        16.0 * s,
        11.0 * s,
        if can_prev {
            [86, 58, 42, 255]
        } else {
            [176, 162, 148, 255]
        },
    );
    let pager_lbl = if hist_total > 0 {
        format!("{hist_pos}/{hist_total}")
    } else {
        "0/0".to_string()
    };
    draw_text_line(
        &mut canvas,
        text_renderer,
        &pager_lbl,
        sc(px + pw + 7.0),
        sc(py + 4.0),
        28.0 * s,
        10.5 * s,
        [116, 96, 80, 255],
    );
    fill_rounded_rect(
        &mut canvas.data,
        w,
        h,
        sc(nx),
        sc(ny),
        sc(nw),
        sc(nh),
        sc(5.0),
        next_bg,
    );
    draw_text_line(
        &mut canvas,
        text_renderer,
        "▶",
        sc(nx + 6.0),
        sc(ny + 3.0),
        16.0 * s,
        11.0 * s,
        if can_next {
            [86, 58, 42, 255]
        } else {
            [176, 162, 148, 255]
        },
    );
    let md_bg = if md_copied {
        [46, 134, 82, 240]
    } else {
        [72, 108, 168, 230]
    };
    fill_rounded_rect(
        &mut canvas.data,
        w,
        h,
        sc(mx),
        sc(my),
        sc(mw),
        sc(mh),
        sc(5.0),
        md_bg,
    );
    draw_text_line(
        &mut canvas,
        text_renderer,
        if md_copied { "✓MD" } else { "MD" },
        sc(mx + if md_copied { 7.0 } else { 13.0 }),
        sc(my + 4.0),
        (mw - 6.0) * s,
        11.0 * s,
        [250, 250, 252, 255],
    );

    // 9. Render Tasks (Left Page) & Execution Results (Right Page) aligned to ruled lines!
    let max_visible_tasks = num_lines.saturating_sub(1).clamp(5, 12);
    let focused_task = diary
        .selected_task
        .and_then(|sel| diary.tasks.iter().find(|t| t.index == sel));
    let detail_card_h = 114.0_f32;
    let detail_card_y = (lh - detail_card_h - 42.0).max(line_start_y + 2.0 * line_step);
    let max_right_rows = if focused_task.is_some() {
        (((detail_card_y - line_start_y - 6.0) / line_step).floor().max(1.0) as usize)
            .min(max_visible_tasks)
    } else {
        max_visible_tasks
    };

    if diary.tasks.is_empty() {
        draw_text_line(
            &mut canvas,
            text_renderer,
            empty_left,
            sc(left_text_x),
            sc(100.0),
            left_text_w * s,
            13.0 * font_boost * s,
            [130, 118, 106, 255],
        );
        draw_text_line(
            &mut canvas,
            text_renderer,
            empty_right,
            sc(right_text_x),
            sc(100.0),
            right_text_w * s,
            13.0 * font_boost * s,
            [130, 118, 106, 255],
        );
    } else {
        for (i, task) in diary.tasks.iter().take(max_visible_tasks).enumerate() {
            let row_y = line_start_y + i as f32 * line_step + 4.0;
            let is_selected = diary.selected_task == Some(task.index);
            // Highlight selected row (soft indigo) or running row (warm highlighter)
            if is_selected {
                fill_rect(
                    &mut canvas.data,
                    w,
                    h,
                    sc(left_text_x - 3.0),
                    sc(row_y - 2.0),
                    sc(left_text_w + 3.0),
                    sc((line_step - 5.0).max(18.0)),
                    [188, 214, 246, 145],
                );
                fill_rect(
                    &mut canvas.data,
                    w,
                    h,
                    sc(left_text_x - 4.0),
                    sc(row_y - 2.0),
                    sc(3.0).max(2),
                    sc((line_step - 5.0).max(18.0)),
                    [62, 108, 178, 240],
                );
                if i < max_right_rows {
                    fill_rect(
                        &mut canvas.data,
                        w,
                        h,
                        sc(right_text_x - 2.0),
                        sc(row_y - 2.0),
                        sc(right_text_w + 2.0),
                        sc((line_step - 5.0).max(18.0)),
                        [188, 214, 246, 115],
                    );
                }
            } else if task.status == DiaryTaskStatus::Running {
                fill_rect(
                    &mut canvas.data,
                    w,
                    h,
                    sc(left_text_x - 2.0),
                    sc(row_y - 2.0),
                    sc(left_text_w + 2.0),
                    sc((line_step - 5.0).max(18.0)),
                    [255, 232, 166, 130],
                );
                if i < max_right_rows {
                    fill_rect(
                        &mut canvas.data,
                        w,
                        h,
                        sc(right_text_x - 2.0),
                        sc(row_y - 2.0),
                        sc(right_text_w + 2.0),
                        sc((line_step - 5.0).max(18.0)),
                        [255, 232, 166, 100],
                    );
                }
            }
            let left_line = format!(
                "{} {}. {}",
                task.status.checkbox(),
                task.index,
                truncate_chars(&task.title, task_max_chars)
            );
            draw_text_line(
                &mut canvas,
                text_renderer,
                &left_line,
                sc(left_text_x),
                sc(row_y),
                left_text_w * s,
                12.5 * font_boost * s,
                task.status.ink_color(),
            );

            if i < max_right_rows {
                let res_text = if !task.result.is_empty() {
                    format!(
                        "{}. {}",
                        task.index,
                        truncate_chars(&task.result, result_max_chars)
                    )
                } else {
                    match (lang, task.status) {
                        (UiLang::Ko, DiaryTaskStatus::Running) => {
                            format!("{}. 실행 중…", task.index)
                        }
                        (UiLang::Ja, DiaryTaskStatus::Running) => {
                            format!("{}. 実行中…", task.index)
                        }
                        (UiLang::En, DiaryTaskStatus::Running) => {
                            format!("{}. Running…", task.index)
                        }
                        (UiLang::Ko, DiaryTaskStatus::Done) => format!("{}. 완료", task.index),
                        (UiLang::Ja, DiaryTaskStatus::Done) => format!("{}. 完了", task.index),
                        (UiLang::En, DiaryTaskStatus::Done) => format!("{}. Done", task.index),
                        _ => format!("{}. —", task.index),
                    }
                };
                draw_text_line(
                    &mut canvas,
                    text_renderer,
                    &res_text,
                    sc(right_text_x),
                    sc(row_y),
                    right_text_w * s,
                    12.5 * font_boost * s,
                    if task.result.is_empty() && task.status == DiaryTaskStatus::Pending {
                        [156, 144, 132, 255]
                    } else {
                        task.status.ink_color()
                    },
                );
            }
        }

        // 10. Focused task full multi-line detail inset card (or subtle discoverability hint)
        if let Some(ft) = focused_task {
            let card_x = right_text_x - 4.0;
            let card_w = right_text_w + 4.0;
            // Warm indigo-framed parchment note card
            fill_rounded_rect(
                &mut canvas.data,
                w,
                h,
                sc(card_x),
                sc(detail_card_y),
                sc(card_w),
                sc(detail_card_h),
                sc(8.0),
                [76, 112, 168, 210],
            );
            fill_rounded_rect(
                &mut canvas.data,
                w,
                h,
                sc(card_x + 1.5),
                sc(detail_card_y + 1.5),
                sc(card_w - 3.0),
                sc(detail_card_h - 3.0),
                sc(7.0),
                [253, 249, 238, 250],
            );
            let detail_hdr = format!(
                "📌 #{} {} {}",
                ft.index,
                truncate_chars(&ft.title, result_max_chars.saturating_sub(6)),
                ft.status.checkbox()
            );
            draw_text_line(
                &mut canvas,
                text_renderer,
                &detail_hdr,
                sc(card_x + 10.0),
                sc(detail_card_y + 8.0),
                (card_w - 18.0) * s,
                12.0 * font_boost * s,
                [48, 76, 128, 255],
            );
            fill_rect(
                &mut canvas.data,
                w,
                h,
                sc(card_x + 8.0),
                sc(detail_card_y + 28.0),
                sc(card_w - 16.0),
                sc(1.0).max(1),
                [188, 202, 224, 210],
            );
            let body_src = if ft.result.trim().is_empty() {
                match lang {
                    UiLang::Ko => "(실행 결과 미기록)",
                    UiLang::Ja => "（実行結果未記録）",
                    UiLang::En => "(No execution result recorded yet)",
                }
            } else {
                ft.result.as_str()
            };
            let wrap_cols = (((card_w - 22.0) / (5.6 * font_boost)).floor() as usize).clamp(26, 96);
            let wrapped = wrap_text_lines(body_src, wrap_cols, 4);
            for (li, line_str) in wrapped.iter().enumerate() {
                draw_text_line(
                    &mut canvas,
                    text_renderer,
                    line_str,
                    sc(card_x + 10.0),
                    sc(detail_card_y + 35.0 + li as f32 * 18.0),
                    (card_w - 18.0) * s,
                    11.5 * font_boost * s,
                    [58, 52, 48, 255],
                );
            }
        } else {
            let hint = match lang {
                UiLang::Ko => "💡 왼쪽 태스크 클릭 시 상세 표시 · MD 버튼으로 복사",
                UiLang::Ja => "💡 左のタスクをクリックで詳細表示 · MDボタンでコピー",
                UiLang::En => "💡 Click any task on the left for detail · MD to copy",
            };
            draw_text_line(
                &mut canvas,
                text_renderer,
                hint,
                sc(right_text_x),
                sc(lh - 56.0),
                (right_text_w - 22.0).max(120.0) * s,
                10.5 * font_boost * s,
                [142, 126, 110, 255],
            );
        }
    }
    *out_canvas = canvas;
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
            "nanikaai_diary_{tag}_{}_{}",
            std::process::id(),
            ns
        ));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn diary_history_persists_atomically_and_caps_at_20() {
        let dir = fresh_dir("hist");
        let mut items = Vec::new();
        for i in 0..25 {
            items.push(TaskDiary {
                title: format!("Run #{i}"),
                updated_at: "2026-12-08 01:00".to_string(),
                tasks: vec![DiaryTask {
                    index: 1,
                    title: format!("Step {i}"),
                    status: DiaryTaskStatus::Done,
                    result: "OK".to_string(),
                }],
                selected_task: None,
            });
        }
        save_diary_history_to(&dir, &items).expect("save history");
        let loaded = load_diary_history_from(&dir);
        assert_eq!(loaded.len(), MAX_DIARY_HISTORY);
        assert_eq!(loaded[0].title, "Run #0");
        assert_eq!(loaded[19].title, "Run #19");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn markdown_export_and_left_row_hit_test_work() {
        let diary = TaskDiary {
            title: "Nightly".to_string(),
            updated_at: "2026-12-08 01:05".to_string(),
            tasks: vec![
                DiaryTask {
                    index: 1,
                    title: "Build".to_string(),
                    status: DiaryTaskStatus::Done,
                    result: "0 warnings".to_string(),
                },
                DiaryTask {
                    index: 2,
                    title: "Release".to_string(),
                    status: DiaryTaskStatus::Running,
                    result: "Uploading".to_string(),
                },
            ],
            selected_task: Some(1),
        };
        let md = format_diary_markdown(&diary);
        assert!(md.contains("# 📓 Nightly (2026-12-08 01:05)"));
        assert!(md.contains("- [x] **1. Build** — 0 warnings"));
        assert!(md.contains("- [ ] **2. Release** *(running)* — Uploading"));

        // Hit row 1 and row 2 on left page, miss right page
        let hit1 = diary_left_row_at_point(DIARY_LOGICAL_W, DIARY_LOGICAL_H, 120.0, 102.0, 2);
        assert_eq!(hit1, Some(1));
        let hit2 = diary_left_row_at_point(DIARY_LOGICAL_W, DIARY_LOGICAL_H, 120.0, 132.0, 2);
        assert_eq!(hit2, Some(2));
        let miss_right = diary_left_row_at_point(DIARY_LOGICAL_W, DIARY_LOGICAL_H, 500.0, 102.0, 2);
        assert_eq!(miss_right, None);
    }

    #[test]
    fn wrap_text_lines_handles_long_cjk_without_overflow() {
        let long = "cargo check --tests 警告 0 件・Phase 0 セキュリティ検査 PASS（個人情報・秘密鍵・未承認AI指示 0 件）";
        let lines = wrap_text_lines(long, 32, 4);
        assert!(lines.len() >= 2 && lines.len() <= 4);
        assert!(lines.join("").contains("セキュリティ"));
    }
}
