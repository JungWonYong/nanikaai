use crate::builtin_tools::is_sensitive_path;
use crate::dialogue_parser::Scope;
use crate::shell_parser::RgbaBitmap;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

pub const MAX_SIDECAR_PARTS: usize = 32;
pub const MIN_CANVAS_DIM: u32 = 16;
pub const MAX_CANVAS_DIM: u32 = 4096;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PartMotionRole {
    Planted,
    Skirt,
    Torso,
    Neck,
    Ribbon,
    Head,
    FaceFeatures,
    HairBack,
    HairSideL,
    HairSideR,
    HairBangs,
    CoatHem,
    Arm,
    Collar,
    Ahoge,
    MochiBody,
    MochiTuft,
    MochiFace,
    MochiPaws,
    MochiGlasses,
    #[default]
    Accessory,
    #[serde(other)]
    Custom,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PatchMode {
    #[default]
    MaskedCopy,
    DiffOverlay,
    AlphaMask,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DynamicPatchSpec {
    pub rect_px: [u32; 4],
    #[serde(default)]
    pub mode: PatchMode,
    #[serde(default)]
    pub mask_texture: Option<String>,
    #[serde(default)]
    pub ref_texture: Option<String>,
    #[serde(default)]
    pub exclude_mask_texture: Option<String>,
    #[serde(default)]
    pub threshold: Option<u8>,
}

fn default_two_zero() -> [f32; 2] {
    [0.0, 0.0]
}

fn default_one() -> f32 {
    1.0
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UvRigTuning {
    #[serde(default)]
    pub neck_v: Option<f32>,
    #[serde(default)]
    pub head_fade: Option<f32>,
    #[serde(default)]
    pub foot_lock_v: Option<f32>,
    #[serde(default)]
    pub breath_amp: Option<f32>,
    #[serde(default)]
    pub gaze_scale: Option<f32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PartLayerSpec {
    pub id: String,
    #[serde(default)]
    pub parent: Option<String>,
    pub texture: String,
    #[serde(default)]
    pub z: i32,
    #[serde(default = "default_two_zero")]
    pub pivot_px: [f32; 2],
    #[serde(default)]
    pub role: PartMotionRole,
    #[serde(default = "default_one")]
    pub opacity: f32,
    #[serde(default = "default_two_zero")]
    pub parallax: [f32; 2],
    #[serde(default)]
    pub rot_deg: f32,
    #[serde(default)]
    pub bend_px: f32,
    #[serde(default = "default_two_zero")]
    pub breath_px: [f32; 2],
    #[serde(default = "default_two_zero")]
    pub scale_breath: [f32; 2],
    #[serde(default)]
    pub spring_omega: Option<f32>,
    #[serde(default)]
    pub spring_zeta: Option<f32>,
    #[serde(default)]
    pub phase_offset: f32,
    #[serde(default)]
    pub dynamic_patch: Option<DynamicPatchSpec>,
    #[serde(default)]
    pub active_surfaces: Vec<i32>,
    #[serde(default)]
    pub hide_on_surfaces: Vec<i32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CharacterRigSpec {
    pub canvas_size: [u32; 2],
    #[serde(default)]
    pub uv_rig: Option<UvRigTuning>,
    #[serde(default)]
    pub surface_overrides: HashMap<String, String>,
    #[serde(default)]
    pub parts: Vec<PartLayerSpec>,
}

fn default_schema_version() -> u32 {
    1
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SidecarLive2dManifest {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub sakura: Option<CharacterRigSpec>,
    #[serde(default)]
    pub kero: Option<CharacterRigSpec>,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default)]
pub struct PartGpuUniform {
    pub inv_row0: [f32; 4], // [ia, ib, ic, canvas_w]
    pub inv_row1: [f32; 4], // [id, ie, if_, canvas_h]
    pub deform: [f32; 4],   // [world_pivot_y, bend_dir_y, bend_span_px, bend_dx]
    pub meta: [f32; 4],     // [active_flag, alpha_mul, crop_x (<0 = full-canvas scale), crop_y]
}

impl PartGpuUniform {
    pub fn identity(canvas_w: f32, canvas_h: f32) -> Self {
        Self {
            inv_row0: [1.0, 0.0, 0.0, canvas_w.max(1.0)],
            inv_row1: [0.0, 1.0, 0.0, canvas_h.max(1.0)],
            deform: [0.0, 1.0, 100.0, 0.0],
            meta: [1.0, 1.0, -1.0, 0.0],
        }
    }

    pub fn to_bytes(&self) -> [u8; 64] {
        let mut out = [0u8; 64];
        let floats = [
            self.inv_row0[0],
            self.inv_row0[1],
            self.inv_row0[2],
            self.inv_row0[3],
            self.inv_row1[0],
            self.inv_row1[1],
            self.inv_row1[2],
            self.inv_row1[3],
            self.deform[0],
            self.deform[1],
            self.deform[2],
            self.deform[3],
            self.meta[0],
            self.meta[1],
            self.meta[2],
            self.meta[3],
        ];
        for (i, v) in floats.iter().enumerate() {
            out[i * 4..(i + 1) * 4].copy_from_slice(&v.to_ne_bytes());
        }
        out
    }
}

#[derive(Clone, Debug, Default)]
struct PartSpring1D {
    pos: f32,
    vel: f32,
}

impl PartSpring1D {
    fn step(&mut self, target: f32, omega: f32, zeta: f32, dt: f32) {
        let sub_dt = dt.clamp(0.001, 0.045) * 0.5;
        let om = omega.clamp(2.0, 28.0);
        let z = zeta.clamp(0.12, 1.2);
        for _ in 0..2 {
            let acc = om * om * (target - self.pos) - 2.0 * z * om * self.vel;
            self.vel = (self.vel + acc * sub_dt).clamp(-10.0, 10.0);
            self.pos = (self.pos + self.vel * sub_dt).clamp(-2.0, 2.0);
        }
    }

    fn reset(&mut self) {
        self.pos = 0.0;
        self.vel = 0.0;
    }
}

#[derive(Clone, Debug)]
struct ResolvedDynamicPatch {
    rect_px: [u32; 4],
    mode: PatchMode,
    /// ROI-cropped (`rect_px`) base pixels, only populated for `MaskedCopy` (saves ~3MB/part).
    base_roi: Option<RgbaBitmap>,
    /// ROI-cropped (`rect_px`) alpha mask.
    mask_alpha: Option<Vec<u8>>,
    mask_size: (u32, u32),
    /// ROI-cropped (`rect_px`) reference bitmap for `DiffOverlay`.
    ref_bitmap: Option<RgbaBitmap>,
    /// ROI-cropped (`rect_px`) exclusion alpha mask.
    exclude_alpha: Option<Vec<u8>>,
    exclude_size: (u32, u32),
    threshold: u8,
}

#[derive(Clone, Debug)]
pub struct LoadedPartLayer {
    pub spec: PartLayerSpec,
    pub parent_idx: Option<usize>,
    pub resolved_tex_path: PathBuf,
    pub base_bitmap: Option<RgbaBitmap>,
    pub current_bitmap: RgbaBitmap,
    /// Optional lossless tight-ROI offset `[x0, y0]` in canvas pixels when static texture is cropped.
    pub crop_offset: Option<[u32; 2]>,
    patch: Option<ResolvedDynamicPatch>,
    spring_x: PartSpring1D,
    spring_y: PartSpring1D,
    pub uniform: PartGpuUniform,
    pub dirty_gpu: bool,
}

#[derive(Clone, Debug)]
pub struct Live2dMotionInputs {
    pub dt: f32,
    pub time_s: f32,
    pub breath: f32,
    pub body_sway: f32,
    pub squish: f32,
    pub talk_bob: f32,
    pub angle_x: f32,
    pub angle_y: f32,
    pub angle_z: f32,
    pub vel_x: f32,
    pub vel_y: f32,
    pub speech_impulse: bool,
}

#[derive(Clone, Debug)]
pub struct LoadedCharacterRig {
    pub sidecar_dir: PathBuf,
    pub canvas_size: [u32; 2],
    pub uv_rig: Option<UvRigTuning>,
    pub surface_overrides: HashMap<i32, PathBuf>,
    surface_override_cache: HashMap<PathBuf, RgbaBitmap>,
    pub parts: Vec<LoadedPartLayer>,
    pub active_surface_id: i32,
    scratch_locals: Vec<Mat2D>,
    scratch_bend_meta: Vec<(f32, f32, f32)>,
    scratch_worlds: Vec<Mat2D>,
    scratch_resolved: Vec<bool>,
    scratch_comp: RgbaBitmap,
}

impl LoadedPartLayer {
    /// Returns true if this layer has no dynamic CPU patch (static texture uploaded once to GPU).
    pub fn is_static_layer(&self) -> bool {
        self.patch.is_none()
    }

    /// Ensures `current_bitmap.data` is loaded in RAM (decoding lazily from validated path if released).
    pub fn ensure_cpu_bitmap(&mut self, _sidecar_dir: &Path) -> Result<(), String> {
        let expected_len = (self.current_bitmap.width as usize)
            .saturating_mul(self.current_bitmap.height as usize)
            .saturating_mul(4);
        if !self.current_bitmap.data.is_empty() && self.current_bitmap.data.len() == expected_len {
            return Ok(());
        }
        self.crop_offset = None;
        self.current_bitmap = load_rgba_file(&self.resolved_tex_path)?;
        Ok(())
    }

    /// Losslessly crops a 1:1 full-canvas static part bitmap to its exact `non_zero_alpha_bbox` (+1px border),
    /// reducing per-part GPU texture VRAM & upload bandwidth by ~85-95% with 0-diff pixel parity.
    pub fn crop_static_to_opaque_roi(&mut self, canvas_w: u32, canvas_h: u32) {
        if self.patch.is_some()
            || self.crop_offset.is_some()
            || self.current_bitmap.data.is_empty()
            || self.current_bitmap.width != canvas_w
            || self.current_bitmap.height != canvas_h
        {
            return;
        }
        if let Some((bx0, by0, bx1, by1)) = self.current_bitmap.non_zero_alpha_bbox() {
            let x0 = bx0.saturating_sub(1);
            let y0 = by0.saturating_sub(1);
            let x1 = bx1.saturating_add(1).min(canvas_w);
            let y1 = by1.saturating_add(1).min(canvas_h);
            let cw = x1.saturating_sub(x0).max(1);
            let ch = y1.saturating_sub(y0).max(1);
            if cw < canvas_w || ch < canvas_h {
                self.current_bitmap = self.current_bitmap.crop_rect(x0, y0, cw, ch);
                self.crop_offset = Some([x0, y0]);
            }
        } else {
            self.current_bitmap = RgbaBitmap::new_transparent(1, 1);
            self.crop_offset = Some([0, 0]);
        }
    }

    /// Syncs `uniform.meta[2..4]` with `crop_offset`.
    #[inline]
    pub fn sync_crop_uniform(&mut self) {
        match self.crop_offset {
            Some([cx, cy]) => {
                self.uniform.meta[2] = cx as f32;
                self.uniform.meta[3] = cy as f32;
            }
            None => {
                self.uniform.meta[2] = -1.0;
                self.uniform.meta[3] = 0.0;
            }
        }
    }

    /// Frees CPU heap memory of a static layer's RGBA buffer once uploaded to GPU,
    /// retaining `width`/`height` metadata for future layout or lazy reload.
    pub fn release_static_cpu_bitmap(&mut self) {
        if self.patch.is_none() && !self.current_bitmap.data.is_empty() {
            self.current_bitmap.data = Vec::new();
        }
    }
}

pub fn is_valid_shell_id(shell_id: &str) -> bool {
    let trimmed = shell_id.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return false;
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains("..") {
        return false;
    }
    true
}

pub fn discover_sidecar_dir(
    shell_id: &str,
    shell_dir: &Path,
    user_data_dir: &Path,
    assets_dir: &Path,
) -> Option<PathBuf> {
    if !is_valid_shell_id(shell_id) {
        return None;
    }
    let candidates = [
        user_data_dir.join("live2d").join(shell_id),
        assets_dir.join("live2d").join(shell_id),
        shell_dir.to_path_buf(),
    ];
    for dir in candidates {
        if dir.join("live2d.json").is_file() {
            return Some(dir);
        }
    }
    None
}

pub fn validate_safe_rel_asset_path(sidecar_dir: &Path, rel: &str) -> Result<PathBuf, String> {
    let canon_base = fs::canonicalize(sidecar_dir)
        .map_err(|e| format!("Cannot canonicalize sidecar base: {e}"))?;
    validate_safe_rel_asset_path_with_base(sidecar_dir, &canon_base, rel)
}

fn validate_safe_rel_asset_path_with_base(
    sidecar_dir: &Path,
    canon_base: &Path,
    rel: &str,
) -> Result<PathBuf, String> {
    let trimmed = rel.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err("Empty or NUL path in sidecar".to_string());
    }
    let rel_norm = trimmed.replace('\\', "/");
    if rel_norm.starts_with('/') || rel_norm.starts_with("\\\\") {
        return Err(format!("Absolute path rejected in sidecar: {rel}"));
    }
    let nb = rel_norm.as_bytes();
    if nb.len() >= 2 && nb[0].is_ascii_alphabetic() && nb[1] == b':' {
        return Err(format!("Drive-qualified path rejected in sidecar: {rel}"));
    }
    let rel_path = Path::new(&rel_norm);
    for comp in rel_path.components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("Disallowed path component in sidecar: {rel}"));
            }
        }
    }
    if is_sensitive_path(rel_path) {
        return Err(format!("Sensitive asset filename blocked in sidecar: {rel}"));
    }
    let joined = sidecar_dir.join(rel_path);
    if is_sensitive_path(&joined) {
        return Err(format!("Sensitive target path blocked in sidecar: {rel}"));
    }
    let canon_file = fs::canonicalize(&joined)
        .map_err(|e| format!("Missing sidecar asset '{rel}': {e}"))?;
    if !canon_file.starts_with(canon_base) {
        return Err(format!("Sidecar path escape rejected: {rel}"));
    }
    if !canon_file.is_file() {
        return Err(format!("Sidecar path is not a regular file: {rel}"));
    }
    Ok(canon_file)
}

fn load_rgba_file(path: &Path) -> Result<RgbaBitmap, String> {
    let file = fs::File::open(path).map_err(|e| format!("Failed opening {:?}: {e}", path))?;
    let reader = std::io::BufReader::with_capacity(64 * 1024, file);
    let img = image::ImageReader::new(reader)
        .with_guessed_format()
        .map_err(|e| format!("Image format guess failed {:?}: {e}", path))?
        .decode()
        .map_err(|e| format!("Image decode failed {:?}: {e}", path))?;
    let rgba = img.into_rgba8();
    let (w, h) = rgba.dimensions();
    if w > MAX_CANVAS_DIM || h > MAX_CANVAS_DIM || w == 0 || h == 0 {
        return Err(format!(
            "Part bitmap dimensions out of bounds: {w}x{h} (limit {MAX_CANVAS_DIM})"
        ));
    }
    Ok(RgbaBitmap {
        width: w,
        height: h,
        data: rgba.into_raw(),
    })
}

/// Crops only the alpha channel inside `rect_px = [x0, y0, x1, y1]` (zero-padded outside `bmp`).
fn crop_alpha_roi(bmp: &RgbaBitmap, rect: [u32; 4], default_outside: u8) -> (Vec<u8>, (u32, u32)) {
    let [rx0, ry0, rx1, ry1] = rect;
    let rw = rx1.saturating_sub(rx0);
    let rh = ry1.saturating_sub(ry0);
    if rw == 0 || rh == 0 {
        return (Vec::new(), (0, 0));
    }
    let mut out = vec![default_outside; (rw as usize) * (rh as usize)];
    let copy_w = rx1.min(bmp.width).saturating_sub(rx0) as usize;
    let copy_h = ry1.min(bmp.height).saturating_sub(ry0) as usize;
    let src_stride = (bmp.width as usize) * 4;
    let dst_stride = rw as usize;
    for dy in 0..copy_h {
        let sy = (ry0 as usize) + dy;
        let src_row = &bmp.data[sy * src_stride + (rx0 as usize) * 4..sy * src_stride + ((rx0 as usize) + copy_w) * 4];
        let dst_row = &mut out[dy * dst_stride..dy * dst_stride + copy_w];
        for (dx, px) in src_row.chunks_exact(4).enumerate() {
            dst_row[dx] = px[3];
        }
    }
    (out, (rw, rh))
}

/// Crops RGBA pixels inside `rect_px = [x0, y0, x1, y1]` into a compact ROI bitmap.
fn crop_rgba_roi(bmp: &RgbaBitmap, rect: [u32; 4]) -> RgbaBitmap {
    let [rx0, ry0, rx1, ry1] = rect;
    let rw = rx1.saturating_sub(rx0);
    let rh = ry1.saturating_sub(ry0);
    if rw == 0 || rh == 0 {
        return RgbaBitmap { width: 0, height: 0, data: Vec::new() };
    }
    let mut out = vec![0u8; (rw as usize) * (rh as usize) * 4];
    let copy_w = rx1.min(bmp.width).saturating_sub(rx0) as usize;
    let copy_h = ry1.min(bmp.height).saturating_sub(ry0) as usize;
    let src_stride = (bmp.width as usize) * 4;
    let dst_stride = (rw as usize) * 4;
    let copy_bytes = copy_w * 4;
    for dy in 0..copy_h {
        let sy = (ry0 as usize) + dy;
        let s0 = sy * src_stride + (rx0 as usize) * 4;
        let d0 = dy * dst_stride;
        out[d0..d0 + copy_bytes].copy_from_slice(&bmp.data[s0..s0 + copy_bytes]);
    }
    RgbaBitmap {
        width: rw,
        height: rh,
        data: out,
    }
}

pub fn load_sidecar_manifest_from_dir(sidecar_dir: &Path) -> Result<SidecarLive2dManifest, String> {
    static MANIFEST_CACHE: std::sync::OnceLock<
        std::sync::Mutex<Option<(PathBuf, Option<std::time::SystemTime>, SidecarLive2dManifest)>>,
    > = std::sync::OnceLock::new();
    let manifest_path = validate_safe_rel_asset_path(sidecar_dir, "live2d.json")?;
    let mtime = fs::metadata(&manifest_path)
        .ok()
        .and_then(|m| m.modified().ok());
    let cache = MANIFEST_CACHE.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some((ref cached_path, cached_mtime, ref cached_manifest)) = *guard {
            if *cached_path == manifest_path && cached_mtime == mtime {
                return Ok(cached_manifest.clone());
            }
        }
    }
    let raw = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("Cannot read live2d.json: {e}"))?;
    let manifest: SidecarLive2dManifest =
        serde_json::from_str(&raw).map_err(|e| format!("Invalid live2d.json schema: {e}"))?;
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((manifest_path, mtime, manifest.clone()));
    }
    Ok(manifest)
}

pub fn load_character_rig(
    sidecar_dir: &Path,
    scope: Scope,
) -> Result<Option<LoadedCharacterRig>, String> {
    load_character_rig_inner(sidecar_dir, scope, false)
}

/// Loads a character rig in streaming mode: static part layers probe PNG dimensions only
/// and decode on demand during GPU upload before immediately releasing CPU RGBA RAM.
pub fn load_character_rig_lazy(
    sidecar_dir: &Path,
    scope: Scope,
) -> Result<Option<LoadedCharacterRig>, String> {
    load_character_rig_inner(sidecar_dir, scope, true)
}

fn load_character_rig_inner(
    sidecar_dir: &Path,
    scope: Scope,
    lazy_static_parts: bool,
) -> Result<Option<LoadedCharacterRig>, String> {
    let manifest = load_sidecar_manifest_from_dir(sidecar_dir)?;
    let spec_opt = match scope {
        Scope::Sakura => manifest.sakura,
        Scope::Kero => manifest.kero,
    };
    let Some(spec) = spec_opt else {
        return Ok(None);
    };
    let cw = spec.canvas_size[0];
    let ch = spec.canvas_size[1];
    if !(MIN_CANVAS_DIM..=MAX_CANVAS_DIM).contains(&cw)
        || !(MIN_CANVAS_DIM..=MAX_CANVAS_DIM).contains(&ch)
    {
        return Err(format!(
            "canvas_size out of allowed bounds ({MIN_CANVAS_DIM}..={MAX_CANVAS_DIM}): {cw}x{ch}"
        ));
    }
    if spec.parts.len() > MAX_SIDECAR_PARTS {
        return Err(format!(
            "Too many parts in sidecar ({} > {MAX_SIDECAR_PARTS})",
            spec.parts.len()
        ));
    }

    let mut ordered = spec.parts.clone();
    ordered.sort_by_key(|p| p.z);

    let mut id_to_idx: HashMap<String, usize> = HashMap::new();
    for (idx, p) in ordered.iter().enumerate() {
        let id_clean = p.id.trim();
        if id_clean.is_empty() {
            return Err("Part id must not be empty".to_string());
        }
        if id_to_idx.insert(id_clean.to_string(), idx).is_some() {
            return Err(format!("Duplicate part id in sidecar: {}", p.id));
        }
    }

    // Resolve parent indices and reject cycles cleanly.
    let mut parent_indices = vec![None; ordered.len()];
    for (idx, p) in ordered.iter().enumerate() {
        if let Some(ref pid) = p.parent {
            let pid_t = pid.trim();
            if !pid_t.is_empty() {
                let p_idx = *id_to_idx
                    .get(pid_t)
                    .ok_or_else(|| format!("Unknown parent bone '{pid_t}' for '{}'", p.id))?;
                parent_indices[idx] = Some(p_idx);
            }
        }
    }
    for i in 0..ordered.len() {
        let mut seen = HashSet::new();
        let mut cur = Some(i);
        while let Some(node) = cur {
            if !seen.insert(node) {
                return Err(format!(
                    "Cyclic parent bone chain detected starting at '{}'",
                    ordered[i].id
                ));
            }
            cur = parent_indices[node];
        }
    }

    let canon_base = fs::canonicalize(sidecar_dir)
        .map_err(|e| format!("Cannot canonicalize sidecar base: {e}"))?;
    let mut aux_decode_cache: HashMap<PathBuf, RgbaBitmap> = HashMap::new();
    let mut layers = Vec::with_capacity(ordered.len());
    for (idx, p) in ordered.into_iter().enumerate() {
        let tex_path = validate_safe_rel_asset_path_with_base(sidecar_dir, &canon_base, &p.texture)?;
        let mut current_bitmap = if p.dynamic_patch.is_some() {
            load_rgba_file(&tex_path)?
        } else if lazy_static_parts {
            RgbaBitmap {
                width: cw,
                height: ch,
                data: Vec::new(),
            }
        } else {
            load_rgba_file(&tex_path)?
        };
        let base_bitmap: Option<RgbaBitmap> = None;

        let patch = if let Some(ref dp) = p.dynamic_patch {
            if dp.rect_px[0] >= dp.rect_px[2] || dp.rect_px[1] >= dp.rect_px[3] {
                return Err(format!("Invalid dynamic_patch rect_px for '{}'", p.id));
            }
            let base_roi = if matches!(dp.mode, PatchMode::MaskedCopy) {
                Some(crop_rgba_roi(&current_bitmap, dp.rect_px))
            } else {
                None
            };
            let (mask_alpha, mask_size) = if let Some(ref mp) = dp.mask_texture {
                let mp_abs = validate_safe_rel_asset_path_with_base(sidecar_dir, &canon_base, mp)?;
                if !aux_decode_cache.contains_key(&mp_abs) {
                    let bmp = load_rgba_file(&mp_abs)?;
                    aux_decode_cache.insert(mp_abs.clone(), bmp);
                }
                let bmp = &aux_decode_cache[&mp_abs];
                let (roi_a, sz) = crop_alpha_roi(bmp, dp.rect_px, 255);
                (Some(roi_a), sz)
            } else {
                (None, (0, 0))
            };
            let ref_bitmap = if let Some(ref rp) = dp.ref_texture {
                let rp_abs = validate_safe_rel_asset_path_with_base(sidecar_dir, &canon_base, rp)?;
                if !aux_decode_cache.contains_key(&rp_abs) {
                    let bmp = load_rgba_file(&rp_abs)?;
                    aux_decode_cache.insert(rp_abs.clone(), bmp);
                }
                let bmp = &aux_decode_cache[&rp_abs];
                Some(crop_rgba_roi(bmp, dp.rect_px))
            } else {
                None
            };
            let (exclude_alpha, exclude_size) = if let Some(ref ep) = dp.exclude_mask_texture {
                let ep_abs = validate_safe_rel_asset_path_with_base(sidecar_dir, &canon_base, ep)?;
                if !aux_decode_cache.contains_key(&ep_abs) {
                    let bmp = load_rgba_file(&ep_abs)?;
                    aux_decode_cache.insert(ep_abs.clone(), bmp);
                }
                let bmp = &aux_decode_cache[&ep_abs];
                let (roi_a, sz) = crop_alpha_roi(bmp, dp.rect_px, 0);
                (Some(roi_a), sz)
            } else {
                (None, (0, 0))
            };
            Some(ResolvedDynamicPatch {
                rect_px: dp.rect_px,
                mode: dp.mode,
                base_roi,
                mask_alpha,
                mask_size,
                ref_bitmap,
                exclude_alpha,
                exclude_size,
                threshold: dp.threshold.unwrap_or(20),
            })
        } else {
            None
        };

        // In streaming/lazy runtime mode, losslessly crop 1:1 dynamic_patch parts to the exact
        // union of their opaque pixels and `dp.rect_px` (+1px border), cutting CPU RAM, GPU VRAM,
        // and expression upload bandwidth by ~80-95% with 0-diff pixel parity.
        let mut crop_offset: Option<[u32; 2]> = None;
        if lazy_static_parts {
            if let Some(ref dp) = patch {
                if current_bitmap.width == cw
                    && current_bitmap.height == ch
                    && !current_bitmap.data.is_empty()
                {
                    let [rx0, ry0, rx1, ry1] = dp.rect_px;
                    let (ux0, uy0, ux1, uy1) = match current_bitmap.non_zero_alpha_bbox() {
                        Some((bx0, by0, bx1, by1)) => {
                            (bx0.min(rx0), by0.min(ry0), bx1.max(rx1), by1.max(ry1))
                        }
                        None => (rx0, ry0, rx1, ry1),
                    };
                    let x0 = ux0.saturating_sub(1).min(cw.saturating_sub(1));
                    let y0 = uy0.saturating_sub(1).min(ch.saturating_sub(1));
                    let x1 = ux1.saturating_add(1).min(cw);
                    let y1 = uy1.saturating_add(1).min(ch);
                    let rw = x1.saturating_sub(x0).max(1);
                    let rh = y1.saturating_sub(y0).max(1);
                    if rw < cw || rh < ch {
                        current_bitmap = current_bitmap.crop_rect(x0, y0, rw, rh);
                        crop_offset = Some([x0, y0]);
                    }
                }
            }
        }

        let init_sid = if scope == Scope::Kero { 10 } else { 0 };
        let mut uniform = PartGpuUniform::identity(cw as f32, ch as f32);
        let init_visible = (p.active_surfaces.is_empty()
            || p.active_surfaces.contains(&init_sid))
            && !p.hide_on_surfaces.contains(&init_sid);
        uniform.meta[0] = if init_visible { 1.0 } else { 0.0 };
        uniform.meta[1] = if init_visible {
            p.opacity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if let Some([cx, cy]) = crop_offset {
            uniform.meta[2] = cx as f32;
            uniform.meta[3] = cy as f32;
        }
        layers.push(LoadedPartLayer {
            spec: p,
            parent_idx: parent_indices[idx],
            resolved_tex_path: tex_path,
            base_bitmap,
            current_bitmap,
            crop_offset,
            patch,
            spring_x: PartSpring1D::default(),
            spring_y: PartSpring1D::default(),
            uniform,
            dirty_gpu: true,
        });
    }

    // Eagerly validate every override path (SPEC-L2D-02) while deferring PNG decode until activated
    // and deduplicating shared target PNGs across multiple surface IDs.
    drop(aux_decode_cache);
    let mut surface_overrides = HashMap::new();
    for (sid_str, rel_path) in &spec.surface_overrides {
        let sid = sid_str
            .trim()
            .parse::<i32>()
            .map_err(|_| format!("Invalid surface_overrides key '{sid_str}' in sidecar"))?;
        let abs = validate_safe_rel_asset_path_with_base(sidecar_dir, &canon_base, rel_path)?;
        surface_overrides.insert(sid, abs);
    }

    let n_layers = layers.len();
    Ok(Some(LoadedCharacterRig {
        sidecar_dir: sidecar_dir.to_path_buf(),
        canvas_size: [cw, ch],
        uv_rig: spec.uv_rig,
        surface_overrides,
        surface_override_cache: HashMap::new(),
        parts: layers,
        active_surface_id: if scope == Scope::Kero { 10 } else { 0 },
        scratch_locals: vec![Mat2D::identity(); n_layers],
        scratch_bend_meta: vec![(1.0, 100.0, 0.0); n_layers],
        scratch_worlds: vec![Mat2D::identity(); n_layers],
        scratch_resolved: vec![false; n_layers],
        scratch_comp: RgbaBitmap {
            width: 0,
            height: 0,
            data: Vec::new(),
        },
    }))
}

pub fn discover_and_load_rig(
    shell_id: &str,
    shell_dir: &Path,
    user_data_dir: &Path,
    assets_dir: &Path,
    scope: Scope,
) -> Option<LoadedCharacterRig> {
    let dir = discover_sidecar_dir(shell_id, shell_dir, user_data_dir, assets_dir)?;
    match load_character_rig(&dir, scope) {
        Ok(opt) => opt,
        Err(err) => {
            eprintln!("[Live2D Sidecar] Ignored rig '{shell_id}': {err}");
            None
        }
    }
}

#[derive(Copy, Clone, Debug)]
struct Mat2D {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

impl Mat2D {
    fn identity() -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 0.0,
            e: 1.0,
            f: 0.0,
        }
    }

    fn mul(self, rhs: Self) -> Self {
        Self {
            a: self.a * rhs.a + self.b * rhs.d,
            b: self.a * rhs.b + self.b * rhs.e,
            c: self.a * rhs.c + self.b * rhs.f + self.c,
            d: self.d * rhs.a + self.e * rhs.d,
            e: self.d * rhs.b + self.e * rhs.e,
            f: self.d * rhs.c + self.e * rhs.f + self.f,
        }
    }

    fn around_pivot(px: f32, py: f32, tx: f32, ty: f32, angle_rad: f32, sx: f32, sy: f32) -> Self {
        let ca = angle_rad.cos();
        let sa = angle_rad.sin();
        let m00 = ca * sx;
        let m01 = -sa * sy;
        let m10 = sa * sx;
        let m11 = ca * sy;
        Self {
            a: m00,
            b: m01,
            c: px + tx - (m00 * px + m01 * py),
            d: m10,
            e: m11,
            f: py + ty - (m10 * px + m11 * py),
        }
    }

    fn map_point(self, x: f32, y: f32) -> (f32, f32) {
        (self.a * x + self.b * y + self.c, self.d * x + self.e * y + self.f)
    }

    fn inverse(self) -> Option<Self> {
        let det = self.a * self.e - self.b * self.d;
        if det.abs() < 1e-5 {
            return None;
        }
        let inv_det = 1.0 / det;
        Some(Self {
            a: self.e * inv_det,
            b: -self.b * inv_det,
            c: (self.b * self.f - self.c * self.e) * inv_det,
            d: -self.d * inv_det,
            e: self.a * inv_det,
            f: (self.c * self.d - self.a * self.f) * inv_det,
        })
    }
}

impl LoadedCharacterRig {
    pub fn reset(&mut self) {
        let cw = self.canvas_size[0] as f32;
        let ch = self.canvas_size[1] as f32;
        let sid = self.active_surface_id;
        for part in &mut self.parts {
            part.spring_x.reset();
            part.spring_y.reset();
            part.uniform = PartGpuUniform::identity(cw, ch);
            let visible = (part.spec.active_surfaces.is_empty()
                || part.spec.active_surfaces.contains(&sid))
                && !part.spec.hide_on_surfaces.contains(&sid);
            part.uniform.meta[0] = if visible { 1.0 } else { 0.0 };
            part.uniform.meta[1] = if visible {
                part.spec.opacity.clamp(0.0, 1.0)
            } else {
                0.0
            };
            part.sync_crop_uniform();
        }
    }

    /// Synchronizes dynamic patches from the current surface ID + overlays, using any matching
    /// clean `surface_overrides` base bitmap (so e.g. Unyu's expressions load unbroken without
    /// painted-on sunglasses while SERIKO overlays and bind accessories still apply cleanly).
    pub fn sync_from_surface_state<'a>(
        &mut self,
        surface_id: i32,
        overlays: impl IntoIterator<Item = (i32, i32, bool, &'a RgbaBitmap)>,
        fallback_composited: &RgbaBitmap,
    ) -> Vec<usize> {
        self.active_surface_id = surface_id;
        let override_path = self.surface_overrides.get(&surface_id).cloned();
        if let Some(ref abs_path) = override_path {
            if !self.surface_override_cache.contains_key(abs_path) {
                if let Ok(loaded) = load_rgba_file(abs_path) {
                    self.surface_override_cache.insert(abs_path.clone(), loaded);
                }
            }
            if let Some(clean_base) = self.surface_override_cache.get(abs_path) {
                let mut ov_iter = overlays.into_iter().peekable();
                if ov_iter.peek().is_none() {
                    return Self::sync_parts_from_composited(&mut self.parts, clean_base);
                } else {
                    self.scratch_comp.width = clean_base.width;
                    self.scratch_comp.height = clean_base.height;
                    self.scratch_comp.data.clear();
                    self.scratch_comp.data.extend_from_slice(&clean_base.data);
                    for (ox, oy, replace, ov) in ov_iter {
                        if replace {
                            self.scratch_comp.replace_rect(ov, ox, oy);
                        } else {
                            self.scratch_comp.alpha_composite(ov, ox, oy);
                        }
                    }
                    return Self::sync_parts_from_composited(&mut self.parts, &self.scratch_comp);
                }
            }
        }
        Self::sync_parts_from_composited(&mut self.parts, fallback_composited)
    }

    /// Updates dynamic sub-rectangles (`dynamic_patch`) from the current 2D `composited` surface bitmap.
    /// Returns indices of parts whose RGBA buffer changed and should be re-uploaded to GPU.
    pub fn sync_from_composited(&mut self, composited: &RgbaBitmap) -> Vec<usize> {
        Self::sync_parts_from_composited(&mut self.parts, composited)
    }

    fn sync_parts_from_composited(parts: &mut [LoadedPartLayer], composited: &RgbaBitmap) -> Vec<usize> {
        let mut dirty_indices = Vec::new();
        let comp_stride = (composited.width as usize) * 4;
        for (idx, part) in parts.iter_mut().enumerate() {
            let Some(ref dp) = part.patch else {
                continue;
            };
            let dst = &mut part.current_bitmap;
            let [cx0, cy0] = part.crop_offset.unwrap_or([0, 0]);
            let dst_max_x = cx0.saturating_add(dst.width);
            let dst_max_y = cy0.saturating_add(dst.height);
            let [rx0, ry0, rx1, ry1] = dp.rect_px;
            let x0 = rx0.max(cx0).min(dst_max_x).min(composited.width);
            let x1 = rx1.min(dst_max_x).min(composited.width);
            let y0 = ry0.max(cy0).min(dst_max_y).min(composited.height);
            let y1 = ry1.min(dst_max_y).min(composited.height);
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            let dst_stride = (dst.width as usize) * 4;
            let mut changed = false;
            match dp.mode {
                PatchMode::MaskedCopy => {
                    let Some(ref base_roi) = dp.base_roi else {
                        continue;
                    };
                    let base_w = base_roi.width as usize;
                    let (mw, mh) = dp.mask_size;
                    for y in y0..y1 {
                        let dy = (y - ry0) as usize;
                        let dst_row = ((y - cy0) as usize) * dst_stride;
                        let comp_row = (y as usize) * comp_stride;
                        let base_row = dy * base_w * 4;
                        let mask_row = dy * (mw as usize);
                        for x in x0..x1 {
                            let dx = (x - rx0) as usize;
                            let m_alpha = dp
                                .mask_alpha
                                .as_ref()
                                .and_then(|ma| {
                                    if (dx as u32) < mw && (dy as u32) < mh {
                                        ma.get(mask_row + dx).copied()
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(255);
                            let b_idx = dst_row + ((x - cx0) as usize) * 4;
                            let new_px = if m_alpha > 127 {
                                let c_idx = comp_row + (x as usize) * 4;
                                [
                                    composited.data[c_idx],
                                    composited.data[c_idx + 1],
                                    composited.data[c_idx + 2],
                                    composited.data[c_idx + 3],
                                ]
                            } else {
                                let br_idx = base_row + dx * 4;
                                [
                                    base_roi.data[br_idx],
                                    base_roi.data[br_idx + 1],
                                    base_roi.data[br_idx + 2],
                                    base_roi.data[br_idx + 3],
                                ]
                            };
                            if dst.data[b_idx..b_idx + 4] != new_px {
                                dst.data[b_idx..b_idx + 4].copy_from_slice(&new_px);
                                changed = true;
                            }
                        }
                    }
                }
                PatchMode::AlphaMask => {
                    let (mw, mh) = dp.mask_size;
                    let (ew, eh) = dp.exclude_size;
                    for y in y0..y1 {
                        let dy = (y - ry0) as usize;
                        let dst_row = ((y - cy0) as usize) * dst_stride;
                        let comp_row = (y as usize) * comp_stride;
                        let mask_row = dy * (mw as usize);
                        let excl_row = dy * (ew as usize);
                        for x in x0..x1 {
                            let dx = (x - rx0) as usize;
                            let m_alpha = dp
                                .mask_alpha
                                .as_ref()
                                .and_then(|ma| {
                                    if (dx as u32) < mw && (dy as u32) < mh {
                                        ma.get(mask_row + dx).copied()
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(255) as u32;
                            let e_alpha = dp
                                .exclude_alpha
                                .as_ref()
                                .and_then(|ea| {
                                    if (dx as u32) < ew && (dy as u32) < eh {
                                        ea.get(excl_row + dx).copied()
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(0) as u32;
                            let c_idx = comp_row + (x as usize) * 4;
                            let comp_a = composited.data[c_idx + 3] as u32;
                            let out_a = ((comp_a * m_alpha * (255 - e_alpha) + 32_512)
                                / (255 * 255))
                                .min(255) as u8;
                            let new_px = if out_a > 0 {
                                [
                                    composited.data[c_idx],
                                    composited.data[c_idx + 1],
                                    composited.data[c_idx + 2],
                                    out_a,
                                ]
                            } else {
                                [0, 0, 0, 0]
                            };
                            let b_idx = dst_row + ((x - cx0) as usize) * 4;
                            if dst.data[b_idx..b_idx + 4] != new_px {
                                dst.data[b_idx..b_idx + 4].copy_from_slice(&new_px);
                                changed = true;
                            }
                        }
                    }
                }
                PatchMode::DiffOverlay => {
                    let (ew, eh) = dp.exclude_size;
                    let thr = dp.threshold;
                    for y in y0..y1 {
                        let dy = (y - ry0) as usize;
                        let dst_row = ((y - cy0) as usize) * dst_stride;
                        let comp_row = (y as usize) * comp_stride;
                        let excl_row = dy * (ew as usize);
                        let ref_row = dp
                            .ref_bitmap
                            .as_ref()
                            .map(|rb| dy * (rb.width as usize) * 4)
                            .unwrap_or(0);
                        for x in x0..x1 {
                            let dx = (x - rx0) as usize;
                            let excl = dp
                                .exclude_alpha
                                .as_ref()
                                .and_then(|ea| {
                                    if (dx as u32) < ew && (dy as u32) < eh {
                                        ea.get(excl_row + dx).copied()
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(0)
                                > 127;
                            let c_idx = comp_row + (x as usize) * 4;
                            let new_px = if excl {
                                [0, 0, 0, 0]
                            } else {
                                let diff_exceeds = if let Some(ref ref_bmp) = dp.ref_bitmap {
                                    if (dx as u32) < ref_bmp.width && (dy as u32) < ref_bmp.height {
                                        let r_idx = ref_row + dx * 4;
                                        let dr = composited.data[c_idx]
                                            .abs_diff(ref_bmp.data[r_idx]);
                                        let dg = composited.data[c_idx + 1]
                                            .abs_diff(ref_bmp.data[r_idx + 1]);
                                        let db = composited.data[c_idx + 2]
                                            .abs_diff(ref_bmp.data[r_idx + 2]);
                                        let da = composited.data[c_idx + 3]
                                            .abs_diff(ref_bmp.data[r_idx + 3]);
                                        dr.max(dg).max(db).max(da) > thr
                                    } else {
                                        composited.data[c_idx + 3] > thr
                                    }
                                } else {
                                    composited.data[c_idx + 3] > thr
                                };
                                if diff_exceeds {
                                    [
                                        composited.data[c_idx],
                                        composited.data[c_idx + 1],
                                        composited.data[c_idx + 2],
                                        composited.data[c_idx + 3],
                                    ]
                                } else {
                                    [0, 0, 0, 0]
                                }
                            };
                            let b_idx = dst_row + ((x - cx0) as usize) * 4;
                            if dst.data[b_idx..b_idx + 4] != new_px {
                                dst.data[b_idx..b_idx + 4].copy_from_slice(&new_px);
                                changed = true;
                            }
                        }
                    }
                }
            }
            if changed {
                part.dirty_gpu = true;
                dirty_indices.push(idx);
            }
        }
        dirty_indices
    }

    pub fn step(&mut self, inp: &Live2dMotionInputs) {
        let cw = self.canvas_size[0] as f32;
        let ch = self.canvas_size[1] as f32;
        let n = self.parts.len();
        if n == 0 {
            return;
        }

        // First compute local transforms + per-part spring updates (reusing scratch buffers — zero heap allocs/frame)
        if self.scratch_locals.len() != n {
            self.scratch_locals.resize(n, Mat2D::identity());
            self.scratch_bend_meta.resize(n, (1.0_f32, 100.0_f32, 0.0_f32));
            self.scratch_worlds.resize(n, Mat2D::identity());
            self.scratch_resolved.resize(n, false);
        }
        let locals = &mut self.scratch_locals;
        let bend_meta = &mut self.scratch_bend_meta;

        for (i, part) in self.parts.iter_mut().enumerate() {
            let sp = &part.spec;
            let ph = sp.phase_offset;
            let omega = sp.spring_omega.unwrap_or(match sp.role {
                PartMotionRole::Ahoge | PartMotionRole::MochiTuft => 14.5,
                PartMotionRole::Skirt | PartMotionRole::CoatHem => 6.8,
                PartMotionRole::Arm => 7.4,
                PartMotionRole::Collar => 9.0,
                PartMotionRole::Ribbon => 9.5,
                PartMotionRole::HairBangs => 10.6,
                PartMotionRole::HairSideL | PartMotionRole::HairSideR => 9.6,
                PartMotionRole::MochiPaws => 11.2,
                PartMotionRole::MochiGlasses => 14.0,
                _ => 8.8,
            });
            let zeta = sp.spring_zeta.unwrap_or(match sp.role {
                PartMotionRole::Ahoge | PartMotionRole::MochiTuft => 0.25,
                PartMotionRole::Skirt | PartMotionRole::CoatHem => 0.44,
                PartMotionRole::Arm => 0.42,
                PartMotionRole::HairBangs => 0.34,
                PartMotionRole::MochiPaws => 0.32,
                PartMotionRole::MochiGlasses => 0.40,
                _ => 0.38,
            });

            let breeze = (inp.time_s * 1.35 + ph).sin() * 0.24 + (inp.time_s * 2.15 + ph).cos() * 0.10;
            let target_x = match sp.role {
                PartMotionRole::Ahoge | PartMotionRole::MochiTuft => {
                    (-inp.vel_x * 0.34
                        + (inp.time_s * 1.9 + ph).sin() * 0.34
                        + if inp.speech_impulse { 0.52 } else { 0.0 })
                    .clamp(-1.8, 1.8)
                }
                PartMotionRole::Skirt => {
                    (-inp.body_sway * 0.44 - inp.vel_x * 0.14 + (inp.time_s * 1.05 + ph).sin() * 0.24)
                        .clamp(-1.5, 1.5)
                }
                PartMotionRole::CoatHem | PartMotionRole::Collar => {
                    (-inp.body_sway * 0.48 - inp.vel_x * 0.18 + breeze * 1.15).clamp(-1.6, 1.6)
                }
                PartMotionRole::Arm => {
                    (-inp.body_sway * 0.38 - inp.vel_x * 0.14 + (inp.time_s * 1.1 + ph).sin() * 0.22)
                        .clamp(-1.5, 1.5)
                }
                PartMotionRole::Ribbon => {
                    (-inp.vel_x * 0.18 - inp.body_sway * 0.24 + (inp.time_s * 1.6 + ph).sin() * 0.28)
                        .clamp(-1.5, 1.5)
                }
                PartMotionRole::MochiPaws => {
                    ((inp.time_s * 2.35 + ph).sin() * 0.62
                        - inp.vel_x * 0.22
                        + inp.talk_bob * 0.85
                        + inp.squish * 18.0)
                        .clamp(-1.8, 1.8)
                }
                PartMotionRole::HairBangs => {
                    (-inp.vel_x * 0.20 - inp.body_sway * 0.14 + breeze * 0.90).clamp(-1.5, 1.5)
                }
                PartMotionRole::HairBack
                | PartMotionRole::HairSideL
                | PartMotionRole::HairSideR => {
                    (-inp.vel_x * 0.22 - inp.body_sway * 0.18 + breeze).clamp(-1.6, 1.6)
                }
                PartMotionRole::MochiGlasses => {
                    (-inp.vel_x * 0.25 + (inp.time_s * 1.45 + ph).sin() * 0.18).clamp(-1.2, 1.2)
                }
                _ => 0.0,
            };
            let target_y = if sp.role == PartMotionRole::MochiGlasses {
                (-inp.vel_y * 0.25
                    + inp.talk_bob * 0.95
                    + inp.squish * 30.0
                    + (inp.breath - 0.5) * 0.35)
                    .clamp(-1.6, 1.6)
            } else {
                (-inp.vel_y * 0.15
                    + inp.breath * 0.22
                    + inp.talk_bob * 0.55
                    + inp.squish * 24.0)
                    .clamp(-1.6, 1.6)
            };

            part.spring_x.step(target_x, omega, zeta, inp.dt);
            part.spring_y.step(target_y, omega * 1.12, zeta, inp.dt);

            let (tx, ty, rot_rad, sx, sy, bend_dir_y, bend_span_px, bend_dx) = match sp.role {
                PartMotionRole::Planted => (
                    0.0,
                    0.0,
                    0.0,
                    1.0 + sp.scale_breath[0] * (inp.breath - 0.5),
                    1.0 + sp.scale_breath[1] * (inp.breath - 0.5),
                    1.0,
                    120.0,
                    0.0,
                ),
                PartMotionRole::Torso => (
                    sp.parallax[0] * inp.body_sway * 2.5 + sp.breath_px[0] * inp.breath,
                    sp.parallax[1] * inp.angle_y * 2.2
                        + sp.breath_px[1] * inp.breath
                        + inp.talk_bob * 1.2
                        - inp.squish * 110.0,
                    (sp.rot_deg.to_radians() * 0.65) * (inp.body_sway * 0.65 + inp.angle_x * 0.35),
                    1.0 + sp.scale_breath[0] * (inp.breath - 0.5) + inp.squish * 1.1,
                    1.0 + sp.scale_breath[1] * (inp.breath - 0.5) - inp.squish * 0.7,
                    1.0,
                    180.0,
                    0.0,
                ),
                PartMotionRole::MochiBody => (
                    sp.parallax[0] * inp.body_sway * 7.5 + sp.breath_px[0] * inp.breath,
                    sp.parallax[1] * inp.angle_y * 4.5
                        + sp.breath_px[1] * inp.breath
                        + inp.talk_bob * 2.2
                        - inp.squish * 140.0,
                    (sp.rot_deg.to_radians() * 0.55) * (inp.body_sway * 0.65 + inp.angle_x * 0.35),
                    1.0 + sp.scale_breath[0] * (inp.breath - 0.5) + inp.squish * 1.1,
                    1.0 + sp.scale_breath[1] * (inp.breath - 0.5) - inp.squish * 0.7,
                    1.0,
                    180.0,
                    0.0,
                ),
                PartMotionRole::Neck => (
                    sp.parallax[0] * inp.angle_x * 0.8,
                    0.0,
                    inp.angle_z * 0.35 + sp.rot_deg.to_radians() * 0.25 * inp.angle_x,
                    1.0,
                    1.0,
                    1.0,
                    80.0,
                    0.0,
                ),
                PartMotionRole::Head => (
                    sp.parallax[0] * inp.angle_x * 1.4,
                    sp.parallax[1] * inp.angle_y * 1.1,
                    inp.angle_z * 1.05
                        + sp.rot_deg.to_radians() * (0.50 * inp.angle_x + 0.16 * inp.talk_bob),
                    1.0,
                    1.0,
                    1.0,
                    120.0,
                    0.0,
                ),
                PartMotionRole::FaceFeatures => (
                    sp.parallax[0] * inp.angle_x * 4.0,
                    sp.parallax[1] * inp.angle_y * 2.8,
                    0.0,
                    1.0,
                    1.0,
                    1.0,
                    100.0,
                    0.0,
                ),
                PartMotionRole::MochiFace => (
                    sp.parallax[0] * inp.angle_x * 8.5 + sp.breath_px[0] * inp.breath,
                    sp.parallax[1] * inp.angle_y * 6.0
                        + sp.breath_px[1] * inp.breath
                        + inp.talk_bob * 1.8,
                    inp.angle_z + sp.rot_deg.to_radians() * 0.45 * inp.angle_x,
                    1.0,
                    1.0,
                    1.0,
                    120.0,
                    0.0,
                ),
                PartMotionRole::HairBangs => (
                    sp.parallax[0] * inp.angle_x * 4.8 + part.spring_x.pos * 1.1,
                    sp.parallax[1] * inp.angle_y * 3.0 + part.spring_y.pos * 0.6,
                    sp.rot_deg.to_radians() * (part.spring_x.pos * 0.72),
                    1.0,
                    1.0,
                    1.0,
                    110.0,
                    sp.bend_px * part.spring_x.pos,
                ),
                PartMotionRole::Ahoge => (
                    sp.parallax[0] * inp.angle_x * 4.0 + part.spring_x.pos * 1.4,
                    sp.parallax[1] * inp.angle_y * 3.0 + part.spring_y.pos * 1.1,
                    sp.rot_deg.to_radians() * (part.spring_x.pos * 0.85),
                    1.0,
                    1.0,
                    -1.0,
                    82.0,
                    sp.bend_px * part.spring_x.pos,
                ),
                PartMotionRole::MochiTuft => (
                    0.0,
                    0.0,
                    sp.rot_deg.to_radians() * (part.spring_x.pos * 0.65),
                    1.0,
                    1.0,
                    -1.0,
                    92.0,
                    sp.bend_px * part.spring_x.pos,
                ),
                PartMotionRole::Skirt => (
                    sp.parallax[0] * (inp.body_sway * 4.0 + part.spring_x.pos * 3.0),
                    sp.breath_px[1] * inp.breath + part.spring_y.pos * 1.0,
                    sp.rot_deg.to_radians() * (part.spring_x.pos * 0.65),
                    1.0 + sp.scale_breath[0] * (inp.breath - 0.5),
                    1.0,
                    1.0,
                    175.0,
                    sp.bend_px * part.spring_x.pos,
                ),
                PartMotionRole::CoatHem => (
                    sp.parallax[0] * (inp.body_sway * 2.4 + part.spring_x.pos * 2.6),
                    sp.breath_px[1] * inp.breath + part.spring_y.pos * 0.7,
                    sp.rot_deg.to_radians() * (part.spring_x.pos * 0.75),
                    1.0 + sp.scale_breath[0] * (inp.breath - 0.5),
                    1.0,
                    1.0,
                    175.0,
                    sp.bend_px * part.spring_x.pos,
                ),
                PartMotionRole::Collar => (
                    sp.parallax[0] * inp.angle_x * 1.8 + part.spring_x.pos * 1.0,
                    sp.breath_px[1] * inp.breath + part.spring_y.pos * 0.5,
                    sp.rot_deg.to_radians() * (part.spring_x.pos * 0.75),
                    1.0 + sp.scale_breath[0] * (inp.breath - 0.5),
                    1.0,
                    1.0,
                    85.0,
                    sp.bend_px * part.spring_x.pos,
                ),
                PartMotionRole::Arm => (
                    sp.parallax[0] * inp.angle_x * 1.6 + part.spring_x.pos * 1.1,
                    sp.breath_px[1] * inp.breath + part.spring_y.pos * 0.8,
                    sp.rot_deg.to_radians()
                        * (part.spring_x.pos * 0.85 + (inp.breath - 0.5) * 0.25),
                    1.0,
                    1.0,
                    1.0,
                    260.0,
                    sp.bend_px * part.spring_x.pos,
                ),
                PartMotionRole::HairBack
                | PartMotionRole::HairSideL
                | PartMotionRole::HairSideR => (
                    sp.parallax[0] * inp.angle_x * 3.2 + part.spring_x.pos * 1.8,
                    sp.parallax[1] * inp.angle_y * 2.4 + part.spring_y.pos * 1.3,
                    sp.rot_deg.to_radians() * (part.spring_x.pos * 0.72),
                    1.0,
                    1.0,
                    1.0,
                    145.0,
                    sp.bend_px * part.spring_x.pos,
                ),
                PartMotionRole::Ribbon => (
                    sp.parallax[0] * inp.angle_x * 2.5 + part.spring_x.pos * 1.2,
                    sp.parallax[1] * inp.angle_y * 2.2
                        + sp.breath_px[1] * inp.breath
                        - inp.talk_bob * 3.6,
                    sp.rot_deg.to_radians()
                        * (part.spring_x.pos * 0.75 + inp.talk_bob * 0.45),
                    1.0 + sp.scale_breath[0] * (inp.breath - 0.5),
                    1.0,
                    1.0,
                    90.0,
                    sp.bend_px * part.spring_x.pos,
                ),
                PartMotionRole::MochiPaws => (
                    sp.parallax[0] * inp.angle_x * 2.5 + part.spring_x.pos * 2.8,
                    -2.2 * inp.breath - inp.talk_bob * 4.2 + part.spring_y.pos * 1.6,
                    sp.rot_deg.to_radians()
                        * (part.spring_x.pos * 0.95 + inp.talk_bob * 0.55),
                    1.0 + sp.scale_breath[0] * (inp.breath - 0.5),
                    1.0,
                    1.0,
                    90.0,
                    sp.bend_px * part.spring_x.pos,
                ),
                PartMotionRole::MochiGlasses => (
                    sp.parallax[0] * inp.angle_x * 6.5 + part.spring_x.pos * 1.6,
                    sp.parallax[1] * inp.angle_y * 5.0 + part.spring_y.pos * 2.6,
                    sp.rot_deg.to_radians() * (inp.angle_x * 0.55 + part.spring_x.pos * 0.65),
                    1.0,
                    1.0,
                    1.0,
                    60.0,
                    0.0,
                ),
                PartMotionRole::Accessory | PartMotionRole::Custom => (
                    sp.parallax[0] * inp.angle_x * 4.0,
                    sp.parallax[1] * inp.angle_y * 3.0 + sp.breath_px[1] * inp.breath,
                    sp.rot_deg.to_radians() * inp.angle_x * 0.45,
                    1.0,
                    1.0,
                    1.0,
                    80.0,
                    sp.bend_px * part.spring_x.pos,
                ),
            };

            locals[i] = Mat2D::around_pivot(
                sp.pivot_px[0],
                sp.pivot_px[1],
                tx,
                ty,
                rot_rad,
                sx,
                sy,
            );
            bend_meta[i] = (bend_dir_y, bend_span_px, bend_dx);
        }

        // Compose world matrices safely (reusing scratch buffers — zero heap allocs/frame).
        let worlds = &mut self.scratch_worlds;
        let resolved = &mut self.scratch_resolved;
        resolved.fill(false);
        fn resolve_world(
            idx: usize,
            locals: &[Mat2D],
            parts: &[LoadedPartLayer],
            worlds: &mut [Mat2D],
            resolved: &mut [bool],
            depth: usize,
        ) -> Mat2D {
            if resolved[idx] {
                return worlds[idx];
            }
            let mat = if depth < locals.len() {
                if let Some(p_idx) = parts[idx].parent_idx {
                    let pw = resolve_world(p_idx, locals, parts, worlds, resolved, depth + 1);
                    pw.mul(locals[idx])
                } else {
                    locals[idx]
                }
            } else {
                locals[idx]
            };
            worlds[idx] = mat;
            resolved[idx] = true;
            mat
        }
        for i in 0..n {
            let _ = resolve_world(i, locals, &self.parts, worlds, resolved, 0);
        }

        for (i, part) in self.parts.iter_mut().enumerate() {
            let w_mat = worlds[i];
            let inv = w_mat.inverse().unwrap_or_else(Mat2D::identity);
            let (_, world_py) = w_mat.map_point(part.spec.pivot_px[0], part.spec.pivot_px[1]);
            let (bdir, bspan, bdx) = bend_meta[i];
            let visible = (part.spec.active_surfaces.is_empty()
                || part.spec.active_surfaces.contains(&self.active_surface_id))
                && !part.spec.hide_on_surfaces.contains(&self.active_surface_id);
            let alpha = if visible {
                part.spec.opacity.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (crop_x, crop_y) = match part.crop_offset {
                Some([cx, cy]) => (cx as f32, cy as f32),
                None => (-1.0, 0.0),
            };
            part.uniform = PartGpuUniform {
                inv_row0: [inv.a, inv.b, inv.c, cw],
                inv_row1: [inv.d, inv.e, inv.f, ch],
                deform: [world_py, bdir, bspan, bdx],
                meta: [if visible { 1.0 } else { 0.0 }, alpha, crop_x, crop_y],
            };
        }
    }

    /// Reference pure-Rust software renderer producing exact premultiplied-alpha then unpremultiplied RGBA
    /// matching the GPU `PART_SHADER_WGSL` math (`rendered` at rest or under current pose `uniform`s).
    /// Uses `u16` fixed-point premultiplied accumulation (50% less transient RAM) + exact screen-space AABB culling.
    pub fn render_cpu_rgba(&self) -> RgbaBitmap {
        let w = self.canvas_size[0];
        let h = self.canvas_size[1];
        let mut pm_acc = vec![0u16; (w as usize) * (h as usize) * 4];
        let mut dirty_y_min = h;
        let mut dirty_y_max = 0u32;

        for part in &self.parts {
            if part.uniform.meta[0] < 0.5 {
                continue;
            }
            let part_alpha = part.uniform.meta[1].clamp(0.0, 1.0);
            if part_alpha <= 0.0005 {
                continue;
            }
            let owned_fallback;
            let (bmp, active_crop) = if !part.current_bitmap.data.is_empty() {
                (&part.current_bitmap, part.crop_offset)
            } else {
                match load_rgba_file(&part.resolved_tex_path) {
                    Ok(loaded) => {
                        owned_fallback = loaded;
                        (&owned_fallback, None)
                    }
                    Err(_) => continue,
                }
            };
            let bw = bmp.width as f32;
            let bh = bmp.height as f32;
            let cw = part.uniform.inv_row0[3].max(1.0);
            let ch = part.uniform.inv_row1[3].max(1.0);
            let (scale_x, scale_y, crop_ox, crop_oy) = match active_crop {
                Some([cx, cy]) => (1.0_f32, 1.0_f32, cx as f32, cy as f32),
                None => (bw / cw, bh / ch, 0.0_f32, 0.0_f32),
            };
            let [ia, ib, ic, _] = part.uniform.inv_row0;
            let [id, ie, if_, _] = part.uniform.inv_row1;
            let [wpy, bdir, bspan, bdx] = part.uniform.deform;

            let Some((bx0, by0, bx1, by1)) = bmp.non_zero_alpha_bbox() else {
                continue;
            };
            let min_sx = (bx0 as f32 - 1.0).max(0.0);
            let max_sx = (bx1 as f32 + 1.0).min(bw);
            let min_sy = (by0 as f32 - 1.0).max(0.0);
            let max_sy = (by1 as f32 + 1.0).min(bh);

            // Compute exact conservative screen-space AABB via forward matrix of the opaque rect + bend margin.
            let (ox_start, ox_end, oy_start, oy_end) = {
                let inv_mat = Mat2D {
                    a: ia,
                    b: ib,
                    c: ic,
                    d: id,
                    e: ie,
                    f: if_,
                };
                if let Some(fwd) = inv_mat.inverse() {
                    let inv_sx = if scale_x > 1e-6 { 1.0 / scale_x } else { 1.0 };
                    let inv_sy = if scale_y > 1e-6 { 1.0 / scale_y } else { 1.0 };
                    let ux0 = (min_sx + crop_ox) * inv_sx + bdx.min(0.0);
                    let ux1 = (max_sx + crop_ox) * inv_sx + bdx.max(0.0);
                    let uy0 = (min_sy + crop_oy) * inv_sy;
                    let uy1 = (max_sy + crop_oy) * inv_sy;
                    let corners = [
                        fwd.map_point(ux0, uy0),
                        fwd.map_point(ux1, uy0),
                        fwd.map_point(ux0, uy1),
                        fwd.map_point(ux1, uy1),
                    ];
                    let mut fx_min = f32::INFINITY;
                    let mut fx_max = f32::NEG_INFINITY;
                    let mut fy_min = f32::INFINITY;
                    let mut fy_max = f32::NEG_INFINITY;
                    for (cx, cy) in corners {
                        fx_min = fx_min.min(cx);
                        fx_max = fx_max.max(cx);
                        fy_min = fy_min.min(cy);
                        fy_max = fy_max.max(cy);
                    }
                    let xs = (fx_min - 1.5).floor().max(0.0) as u32;
                    let xe = ((fx_max + 1.5).ceil().max(0.0) as u32).min(w);
                    let ys = (fy_min - 1.5).floor().max(0.0) as u32;
                    let ye = ((fy_max + 1.5).ceil().max(0.0) as u32).min(h);
                    (xs, xe, ys, ye)
                } else {
                    (0, w, 0, h)
                }
            };
            if ox_start >= ox_end || oy_start >= oy_end {
                continue;
            }
            dirty_y_min = dirty_y_min.min(oy_start);
            dirty_y_max = dirty_y_max.max(oy_end);

            let inv_255 = 1.0_f32 / 255.0;
            let inv_bspan = 1.0_f32 / bspan.max(1.0);
            let dsy_dx = id * scale_y;
            let dsx_dx = ia * scale_x;
            let bmp_w = bmp.width;
            let bx_lim = bmp_w as i32 - 1;
            let by_lim = bmp.height as i32 - 1;
            let fx_start = ox_start as f32 + 0.5;

            for oy in oy_start..oy_end {
                let fy = oy as f32 + 0.5;
                let rel = (((fy - wpy) * bdir) * inv_bspan).clamp(0.0, 1.0);
                let bend = bdx * rel * rel;
                let mut sy = (id * fx_start + ie * fy + if_) * scale_y;
                if dsy_dx == 0.0 && (sy - crop_oy < min_sy || sy - crop_oy >= max_sy) {
                    continue;
                }
                let mut sx = (ia * fx_start + ib * fy + ic - bend) * scale_x;
                let row_dst = (oy * w) as usize;
                for ox in ox_start..ox_end {
                    let cur_sy = sy - crop_oy;
                    let cur_sx = sx - crop_ox;
                    sy += dsy_dx;
                    sx += dsx_dx;
                    if cur_sy < min_sy || cur_sy >= max_sy || cur_sx < min_sx || cur_sx >= max_sx {
                        continue;
                    }
                    let px = cur_sx - 0.5;
                    let py = cur_sy - 0.5;
                    let fpx = px.floor();
                    let fpy = py.floor();
                    let p0x = fpx as i32;
                    let p0y = fpy as i32;
                    let x0 = p0x.clamp(0, bx_lim) as u32;
                    let y0 = p0y.clamp(0, by_lim) as u32;
                    let x1 = (p0x + 1).clamp(0, bx_lim) as u32;
                    let y1 = (p0y + 1).clamp(0, by_lim) as u32;

                    let row0 = (y0 * bmp_w) as usize;
                    let row1 = (y1 * bmp_w) as usize;
                    let i00 = (row0 + x0 as usize) * 4;
                    let i10 = (row0 + x1 as usize) * 4;
                    let i01 = (row1 + x0 as usize) * 4;
                    let i11 = (row1 + x1 as usize) * 4;
                    let a00 = bmp.data[i00 + 3];
                    let a10 = bmp.data[i10 + 3];
                    let a01 = bmp.data[i01 + 3];
                    let a11 = bmp.data[i11 + 3];
                    if (a00 | a10 | a01 | a11) == 0 {
                        continue;
                    }

                    let fr_x = px - fpx;
                    let fr_y = py - fpy;
                    let w00 = (1.0 - fr_x) * (1.0 - fr_y);
                    let w10 = fr_x * (1.0 - fr_y);
                    let w01 = (1.0 - fr_x) * fr_y;
                    let w11 = fr_x * fr_y;

                    let f00 = a00 as f32 * inv_255 * w00;
                    let f10 = a10 as f32 * inv_255 * w10;
                    let f01 = a01 as f32 * inv_255 * w01;
                    let f11 = a11 as f32 * inv_255 * w11;
                    let sa = (f00 + f10 + f01 + f11) * part_alpha;
                    if sa <= 0.0005 {
                        continue;
                    }
                    let k = inv_255 * part_alpha * 65535.0;
                    let sr = (bmp.data[i00] as f32 * f00
                        + bmp.data[i10] as f32 * f10
                        + bmp.data[i01] as f32 * f01
                        + bmp.data[i11] as f32 * f11)
                        * k;
                    let sg = (bmp.data[i00 + 1] as f32 * f00
                        + bmp.data[i10 + 1] as f32 * f10
                        + bmp.data[i01 + 1] as f32 * f01
                        + bmp.data[i11 + 1] as f32 * f11)
                        * k;
                    let sb = (bmp.data[i00 + 2] as f32 * f00
                        + bmp.data[i10 + 2] as f32 * f10
                        + bmp.data[i01 + 2] as f32 * f01
                        + bmp.data[i11 + 2] as f32 * f11)
                        * k;
                    let sa_scaled = sa * 65535.0;

                    let d_idx = (row_dst + ox as usize) * 4;
                    let inv_a = 1.0 - sa;
                    pm_acc[d_idx] = (sr + pm_acc[d_idx] as f32 * inv_a).round().clamp(0.0, 65535.0) as u16;
                    pm_acc[d_idx + 1] =
                        (sg + pm_acc[d_idx + 1] as f32 * inv_a).round().clamp(0.0, 65535.0) as u16;
                    pm_acc[d_idx + 2] =
                        (sb + pm_acc[d_idx + 2] as f32 * inv_a).round().clamp(0.0, 65535.0) as u16;
                    pm_acc[d_idx + 3] =
                        (sa_scaled + pm_acc[d_idx + 3] as f32 * inv_a).round().clamp(0.0, 65535.0) as u16;
                }
            }
        }

        let mut out = RgbaBitmap::new_transparent(w, h);
        if dirty_y_min < dirty_y_max {
            let start_px = (dirty_y_min * w) as usize;
            let end_px = (dirty_y_max * w) as usize;
            let a_to_u8 = 255.0_f32 / 65535.0_f32;
            for px_idx in start_px..end_px {
                let s = px_idx * 4;
                let a_u16 = pm_acc[s + 3];
                if a_u16 < 129 {
                    continue;
                }
                let a = a_u16 as f32;
                let inv_a_255 = 255.0_f32 / a;
                out.data[s] = (pm_acc[s] as f32 * inv_a_255).round().clamp(0.0, 255.0) as u8;
                out.data[s + 1] = (pm_acc[s + 1] as f32 * inv_a_255).round().clamp(0.0, 255.0) as u8;
                out.data[s + 2] = (pm_acc[s + 2] as f32 * inv_a_255).round().clamp(0.0, 255.0) as u8;
                out.data[s + 3] = (a * a_to_u8).round().clamp(0.0, 255.0) as u8;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_gpu_uniform_is_64_bytes() {
        assert_eq!(std::mem::size_of::<PartGpuUniform>(), 64);
    }

    #[test]
    fn neo_default_sidecar_loads_and_renders_expressions() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let assets = root.join("assets");
        let shell_dir = assets.join("shells").join("neo_default");
        let tmp_user = std::env::temp_dir().join("nanikaai-l2d-unit");
        let mut sak_rig =
            discover_and_load_rig("neo_default", &shell_dir, &tmp_user, &assets, Scope::Sakura)
                .expect("Sakura rig should load");
        assert!(sak_rig.parts.len() >= 18);
        let unyu_rig =
            discover_and_load_rig("neo_default", &shell_dir, &tmp_user, &assets, Scope::Kero)
                .expect("Unyu rig should load");
        assert!(unyu_rig.parts.len() >= 6);

        sak_rig.step(&Live2dMotionInputs {
            dt: 0.033,
            time_s: 1.4,
            breath: 0.7,
            body_sway: 0.4,
            squish: 0.01,
            talk_bob: 0.2,
            angle_x: 0.8,
            angle_y: -0.3,
            angle_z: 0.025,
            vel_x: 1.2,
            vel_y: -0.4,
            speech_impulse: true,
        });
        let rendered = sak_rig.render_cpu_rgba();
        assert!(rendered.count_opaque_pixels() > 50_000);
    }

    #[test]
    fn lazy_static_parts_avoid_eager_cpu_ram_and_render_losslessly() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let sidecar = root.join("assets").join("live2d").join("neo_default");
        let mut lazy_rig = load_character_rig_lazy(&sidecar, Scope::Sakura)
            .expect("lazy rig should load")
            .expect("sakura rig present");
        let static_empty = lazy_rig
            .parts
            .iter()
            .filter(|p| p.is_static_layer() && p.current_bitmap.data.is_empty())
            .count();
        assert!(
            static_empty >= 15,
            "expected lazy static layers to hold 0 bytes on CPU before GPU upload (got {static_empty})"
        );
        // On-demand decode + post-upload release cycle
        let sidecar_dir = lazy_rig.sidecar_dir.clone();
        let first_static = lazy_rig
            .parts
            .iter_mut()
            .find(|p| p.is_static_layer())
            .unwrap();
        first_static.ensure_cpu_bitmap(&sidecar_dir).unwrap();
        assert!(!first_static.current_bitmap.data.is_empty());
        first_static.release_static_cpu_bitmap();
        assert!(first_static.current_bitmap.data.is_empty());
        assert!(first_static.current_bitmap.width > 0 && first_static.current_bitmap.height > 0);
        // Lossless CPU render even after static CPU bitmaps are released
        let rendered = lazy_rig.render_cpu_rgba();
        assert!(rendered.count_opaque_pixels() > 50_000);
    }

    #[test]
    fn cropped_static_parts_render_pixel_exact_parity() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let sidecar = root.join("assets").join("live2d").join("neo_default");
        let mut rig_full = load_character_rig(&sidecar, Scope::Sakura)
            .expect("full rig")
            .expect("sakura");
        let mut rig_crop = rig_full.clone();
        let inputs = Live2dMotionInputs {
            dt: 0.033,
            time_s: 2.1,
            breath: 0.5,
            body_sway: -0.3,
            squish: 0.008,
            talk_bob: 0.15,
            angle_x: -0.6,
            angle_y: 0.4,
            angle_z: -0.02,
            vel_x: -0.8,
            vel_y: 0.3,
            speech_impulse: false,
        };
        rig_full.step(&inputs);
        let full_bytes: usize = rig_crop
            .parts
            .iter()
            .filter(|p| p.is_static_layer())
            .map(|p| p.current_bitmap.data.len())
            .sum();
        let [cw, ch] = rig_crop.canvas_size;
        for part in &mut rig_crop.parts {
            part.crop_static_to_opaque_roi(cw, ch);
        }
        let crop_bytes: usize = rig_crop
            .parts
            .iter()
            .filter(|p| p.is_static_layer())
            .map(|p| p.current_bitmap.data.len())
            .sum();
        assert!(
            crop_bytes * 6 < full_bytes,
            "expected >83% GPU texture RAM reduction: full={full_bytes}, crop={crop_bytes}"
        );
        rig_crop.step(&inputs);
        let out_full = rig_full.render_cpu_rgba();
        let out_crop = rig_crop.render_cpu_rgba();
        assert_eq!(out_full.data.len(), out_crop.data.len());
        let mut max_alpha_diff = 0u8;
        let mut max_premul_diff = 0u8;
        let mut diff_pixels = 0usize;
        for (p1, p2) in out_full
            .data
            .chunks_exact(4)
            .zip(out_crop.data.chunks_exact(4))
        {
            let da = p1[3].abs_diff(p2[3]);
            max_alpha_diff = max_alpha_diff.max(da);
            let mut pmax = da;
            for c in 0..3 {
                let pm1 = ((p1[c] as u32 * p1[3] as u32 + 127) / 255) as u8;
                let pm2 = ((p2[c] as u32 * p2[3] as u32 + 127) / 255) as u8;
                let dp = pm1.abs_diff(pm2);
                max_premul_diff = max_premul_diff.max(dp);
                pmax = pmax.max(dp);
            }
            if pmax > 0 {
                diff_pixels += 1;
            }
        }
        assert!(
            max_alpha_diff <= 1 && max_premul_diff <= 1 && diff_pixels < 64,
            "cropped static parts must match uncropped within 1-ULP (alpha_diff={max_alpha_diff}, premul_diff={max_premul_diff}, diff_pixels={diff_pixels})"
        );
    }

    #[test]
    fn cropped_dynamic_patch_parts_render_pixel_exact_parity() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let sidecar = root.join("assets").join("live2d").join("neo_default");
        let shell_dir = root.join("assets").join("shells").join("neo_default");
        let s11_bmp = load_rgba_file(&shell_dir.join("surface11.png")).expect("surface11");

        let mut rig_full = load_character_rig(&sidecar, Scope::Kero)
            .expect("full kero rig")
            .expect("kero");
        let mut rig_lazy = load_character_rig_lazy(&sidecar, Scope::Kero)
            .expect("lazy kero rig")
            .expect("kero");

        let full_dyn_bytes: usize = rig_full
            .parts
            .iter()
            .filter(|p| !p.is_static_layer())
            .map(|p| p.current_bitmap.data.len())
            .sum();
        let lazy_dyn_bytes: usize = rig_lazy
            .parts
            .iter()
            .filter(|p| !p.is_static_layer())
            .map(|p| p.current_bitmap.data.len())
            .sum();
        assert!(
            lazy_dyn_bytes * 4 < full_dyn_bytes,
            "expected >75% dynamic_patch RAM/VRAM reduction: full={full_dyn_bytes}, lazy={lazy_dyn_bytes}"
        );

        let _ = rig_full.sync_from_surface_state(11, std::iter::empty(), &s11_bmp);
        let _ = rig_lazy.sync_from_surface_state(11, std::iter::empty(), &s11_bmp);

        let out_full = rig_full.render_cpu_rgba();
        let out_lazy = rig_lazy.render_cpu_rgba();
        assert_eq!(out_full.data.len(), out_lazy.data.len());
        let mut max_diff = 0u8;
        for (a, b) in out_full.data.iter().zip(out_lazy.data.iter()) {
            max_diff = max_diff.max(a.abs_diff(*b));
        }
        assert!(
            max_diff <= 1,
            "cropped dynamic_patch parts must match uncropped within 1-ULP (max_diff={max_diff})"
        );
    }
}
