use encoding_rs::SHIFT_JIS;
use image::GenericImageView;
use rand::seq::SliceRandom;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::Instant;
use zip::ZipArchive;

use crate::dialogue_parser::Scope;

pub const CURATED_SHELL_ORDER: &[&str] = &[
    "neo_default",
    "akari_default",
    "master",
    "mayura",
    "mayura_santa",
    "futaba",
    "naru",
    "seriko",
    "ninni",
    "dokuko",
    "yohko",
    "kikka_master",
];

pub const CURATED_BALLOON_ORDER: &[&str] = &[
    "clean_default",
    "default",
    "default_dot",
    "twin tail",
    "wiz",
    "emily4",
    "switch_L",
];

#[derive(Debug, Clone)]
pub struct RgbaBitmap {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl RgbaBitmap {
    pub fn new_transparent(width: u32, height: u32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        Self {
            width: w,
            height: h,
            data: vec![0u8; (w as usize) * (h as usize) * 4],
        }
    }

    /// Resets dimensions and clears pixels to transparent zero in-place, reusing heap capacity.
    pub fn reset_transparent(&mut self, width: u32, height: u32) {
        let w = width.max(1);
        let h = height.max(1);
        let needed = (w as usize).saturating_mul(h as usize).saturating_mul(4);
        self.width = w;
        self.height = h;
        if self.data.len() == needed {
            self.data.fill(0);
        } else {
            self.data.clear();
            self.data.resize(needed, 0);
        }
    }

    /// Copies another bitmap's dimensions and pixels in-place, reusing existing heap capacity.
    pub fn copy_from(&mut self, src: &RgbaBitmap) {
        self.width = src.width;
        self.height = src.height;
        if self.data.len() == src.data.len() {
            self.data.copy_from_slice(&src.data);
        } else {
            self.data.clear();
            self.data.extend_from_slice(&src.data);
        }
    }

    pub fn from_solid(width: u32, height: u32, r: u8, g: u8, b: u8, a: u8) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        let px_count = (w as usize) * (h as usize);
        let mut data = vec![0u8; px_count * 4];
        let color = [r, g, b, a];
        for px in data.chunks_exact_mut(4) {
            px.copy_from_slice(&color);
        }
        Self {
            width: w,
            height: h,
            data,
        }
    }

    pub fn is_opaque_at(&self, x: i32, y: i32) -> bool {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return false;
        }
        let idx = ((y as u32 * self.width + x as u32) * 4 + 3) as usize;
        self.data.get(idx).copied().unwrap_or(0) > 20
    }

    pub fn count_opaque_pixels(&self) -> usize {
        self.data.chunks_exact(4).filter(|px| px[3] > 20).count()
    }

    pub fn opaque_bbox(&self) -> Option<(i32, i32, i32, i32)> {
        let w = self.width as usize;
        let h = self.height as usize;
        if w == 0 || h == 0 || self.data.len() < w * h * 4 {
            return None;
        }
        let stride = w * 4;
        let mut min_x = w;
        let mut min_y = h;
        let mut max_x = 0usize;
        let mut max_y = 0usize;
        for y in 0..h {
            let row = &self.data[y * stride..(y + 1) * stride];
            let mut left = None;
            for x in 0..w {
                if row[x * 4 + 3] > 20 {
                    left = Some(x);
                    break;
                }
            }
            let Some(lx) = left else {
                continue;
            };
            if y < min_y {
                min_y = y;
            }
            max_y = y + 1;
            if lx < min_x {
                min_x = lx;
            }
            // Only scan right edge if it can expand max_x beyond what we already know.
            let right_stop = max_x.max(lx + 1);
            for x in (right_stop..w).rev() {
                if row[x * 4 + 3] > 20 {
                    max_x = x + 1;
                    break;
                }
            }
            if max_x < lx + 1 {
                max_x = lx + 1;
            }
        }
        if min_x < max_x && min_y < max_y {
            Some((min_x as i32, min_y as i32, max_x as i32, max_y as i32))
        } else {
            None
        }
    }

    /// Exact non-zero alpha bounding box `(x0, y0, x1, y1)` (`alpha > 0`) for lossless ROI cropping.
    pub fn non_zero_alpha_bbox(&self) -> Option<(u32, u32, u32, u32)> {
        let w = self.width as usize;
        let h = self.height as usize;
        if w == 0 || h == 0 || self.data.len() < w * h * 4 {
            return None;
        }
        let stride = w * 4;
        let mut min_x = w;
        let mut min_y = h;
        let mut max_x = 0usize;
        let mut max_y = 0usize;
        for y in 0..h {
            let row = &self.data[y * stride..(y + 1) * stride];
            let mut left = None;
            for x in 0..w {
                if row[x * 4 + 3] > 0 {
                    left = Some(x);
                    break;
                }
            }
            let Some(lx) = left else {
                continue;
            };
            if y < min_y {
                min_y = y;
            }
            max_y = y + 1;
            if lx < min_x {
                min_x = lx;
            }
            let right_stop = max_x.max(lx + 1);
            for x in (right_stop..w).rev() {
                if row[x * 4 + 3] > 0 {
                    max_x = x + 1;
                    break;
                }
            }
            if max_x < lx + 1 {
                max_x = lx + 1;
            }
        }
        if min_x < max_x && min_y < max_y {
            Some((min_x as u32, min_y as u32, max_x as u32, max_y as u32))
        } else {
            None
        }
    }

    /// Crops a sub-rectangle `[x0..x0+w, y0..y0+h]` via contiguous row `copy_from_slice`.
    pub fn crop_rect(&self, x0: u32, y0: u32, w: u32, h: u32) -> RgbaBitmap {
        let cw = w.min(self.width.saturating_sub(x0)).max(1);
        let ch = h.min(self.height.saturating_sub(y0)).max(1);
        let src_stride = (self.width as usize) * 4;
        let dst_stride = (cw as usize) * 4;
        let mut out = vec![0u8; dst_stride * (ch as usize)];
        if x0 < self.width && y0 < self.height {
            let valid_h = ch.min(self.height - y0) as usize;
            let valid_bytes = (cw.min(self.width - x0) as usize) * 4;
            let sx_off = (x0 as usize) * 4;
            for ry in 0..valid_h {
                let s_off = ((y0 as usize) + ry) * src_stride + sx_off;
                let d_off = ry * dst_stride;
                out[d_off..d_off + valid_bytes]
                    .copy_from_slice(&self.data[s_off..s_off + valid_bytes]);
            }
        }
        RgbaBitmap {
            width: cw,
            height: ch,
            data: out,
        }
    }

    pub fn resized(&self, new_w: u32, new_h: u32) -> Self {
        let nw = new_w.max(1);
        let nh = new_h.max(1);
        if nw == self.width && nh == self.height {
            return self.clone();
        }
        if let Some(img) = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(
            self.width,
            self.height,
            &self.data[..],
        ) {
            let scaled = image::imageops::resize(
                &img,
                nw,
                nh,
                image::imageops::FilterType::CatmullRom,
            );
            return Self {
                width: nw,
                height: nh,
                data: scaled.into_raw(),
            };
        }
        Self::new_transparent(nw, nh)
    }

    pub fn alpha_composite(&mut self, src: &RgbaBitmap, dst_x: i32, dst_y: i32) {
        let sw = src.width as i32;
        let sh = src.height as i32;
        let dw = self.width as i32;
        let dh = self.height as i32;
        if sw <= 0 || sh <= 0 || dw <= 0 || dh <= 0 {
            return;
        }
        let sy_start = (-dst_y).max(0);
        let sy_end = sh.min(dh - dst_y);
        let sx_start = (-dst_x).max(0);
        let sx_end = sw.min(dw - dst_x);
        if sy_start >= sy_end || sx_start >= sx_end {
            return;
        }
        let span_px = (sx_end - sx_start) as usize;
        let src_stride = (src.width as usize) * 4;
        let dst_stride = (self.width as usize) * 4;
        let sx_off = (sx_start as usize) * 4;
        let dx_off = ((dst_x + sx_start) as usize) * 4;
        let span_bytes = span_px * 4;

        for sy in sy_start..sy_end {
            let s_row = (sy as usize) * src_stride + sx_off;
            let d_row = ((dst_y + sy) as usize) * dst_stride + dx_off;
            let s_slice = &src.data[s_row..s_row + span_bytes];
            let d_slice = &mut self.data[d_row..d_row + span_bytes];
            for (sp, dp) in s_slice.chunks_exact(4).zip(d_slice.chunks_exact_mut(4)) {
                let sa = sp[3] as u32;
                if sa == 0 {
                    continue;
                }
                if sa == 255 {
                    dp.copy_from_slice(sp);
                    continue;
                }
                let da = dp[3] as u32;
                if da == 0 {
                    dp.copy_from_slice(sp);
                    continue;
                }
                let sr = sp[0] as u32;
                let sg = sp[1] as u32;
                let sb = sp[2] as u32;
                let dr = dp[0] as u32;
                let dg = dp[1] as u32;
                let db = dp[2] as u32;

                let inv_sa = 255 - sa;
                if da == 255 {
                    let rx = sr * sa + dr * inv_sa + 128;
                    let gx = sg * sa + dg * inv_sa + 128;
                    let bx = sb * sa + db * inv_sa + 128;
                    dp[0] = ((rx + (rx >> 8)) >> 8) as u8;
                    dp[1] = ((gx + (gx >> 8)) >> 8) as u8;
                    dp[2] = ((bx + (bx >> 8)) >> 8) as u8;
                    continue;
                }
                let da_t = da * inv_sa + 128;
                let da_inv = (da_t + (da_t >> 8)) >> 8;
                let out_a = sa + da_inv;
                if out_a == 0 {
                    dp.copy_from_slice(&[0, 0, 0, 0]);
                } else {
                    let r_num = sr * sa + dr * da_inv;
                    let g_num = sg * sa + dg * da_inv;
                    let b_num = sb * sa + db * da_inv;
                    dp[0] = (r_num / out_a).min(255) as u8;
                    dp[1] = (g_num / out_a).min(255) as u8;
                    dp[2] = (b_num / out_a).min(255) as u8;
                    dp[3] = out_a.min(255) as u8;
                }
            }
        }
    }

    /// Overwrites destination pixels directly with `src` RGBA (Ukagaka SERIKO `replace` mode).
    pub fn replace_rect(&mut self, src: &RgbaBitmap, dst_x: i32, dst_y: i32) {
        let sw = src.width as i32;
        let sh = src.height as i32;
        let dw = self.width as i32;
        let dh = self.height as i32;
        if sw <= 0 || sh <= 0 || dw <= 0 || dh <= 0 {
            return;
        }
        let sy_start = (-dst_y).max(0);
        let sy_end = sh.min(dh - dst_y);
        let sx_start = (-dst_x).max(0);
        let sx_end = sw.min(dw - dst_x);
        if sy_start >= sy_end || sx_start >= sx_end {
            return;
        }
        let span_bytes = ((sx_end - sx_start) as usize) * 4;
        let src_stride = (src.width as usize) * 4;
        let dst_stride = (self.width as usize) * 4;
        let sx_off = (sx_start as usize) * 4;
        let dx_off = ((dst_x + sx_start) as usize) * 4;

        for sy in sy_start..sy_end {
            let s_row = (sy as usize) * src_stride + sx_off;
            let d_row = ((dst_y + sy) as usize) * dst_stride + dx_off;
            self.data[d_row..d_row + span_bytes]
                .copy_from_slice(&src.data[s_row..s_row + span_bytes]);
        }
    }

    /// Fast-path alpha blend for caller-verified in-bounds pixel byte offset `didx` (4-byte aligned).
    #[inline(always)]
    pub fn blend_at_offset(&mut self, didx: usize, r: u8, g: u8, b: u8, a: u8) {
        if a == 255 {
            self.data[didx] = r;
            self.data[didx + 1] = g;
            self.data[didx + 2] = b;
            self.data[didx + 3] = 255;
            return;
        }
        let da = self.data[didx + 3] as u32;
        if da == 0 {
            self.data[didx] = r;
            self.data[didx + 1] = g;
            self.data[didx + 2] = b;
            self.data[didx + 3] = a;
            return;
        }
        let sa = a as u32;
        let inv_sa = 255 - sa;
        if da == 255 {
            let rx = r as u32 * sa + self.data[didx] as u32 * inv_sa + 128;
            let gx = g as u32 * sa + self.data[didx + 1] as u32 * inv_sa + 128;
            let bx = b as u32 * sa + self.data[didx + 2] as u32 * inv_sa + 128;
            self.data[didx] = ((rx + (rx >> 8)) >> 8) as u8;
            self.data[didx + 1] = ((gx + (gx >> 8)) >> 8) as u8;
            self.data[didx + 2] = ((bx + (bx >> 8)) >> 8) as u8;
            return;
        }
        let d_t = da * inv_sa + 128;
        let d_mul = (d_t + (d_t >> 8)) >> 8;
        let out_a = sa + d_mul;
        if out_a > 0 {
            self.data[didx] = ((r as u32 * sa + self.data[didx] as u32 * d_mul) / out_a).min(255) as u8;
            self.data[didx + 1] = ((g as u32 * sa + self.data[didx + 1] as u32 * d_mul) / out_a).min(255) as u8;
            self.data[didx + 2] = ((b as u32 * sa + self.data[didx + 2] as u32 * d_mul) / out_a).min(255) as u8;
            self.data[didx + 3] = out_a.min(255) as u8;
        }
    }

    #[inline]
    pub fn blend_pixel(&mut self, x: i32, y: i32, r: u8, g: u8, b: u8, a: u8) {
        if a == 0 || x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let didx = ((y as u32 * self.width + x as u32) * 4) as usize;
        self.blend_at_offset(didx, r, g, b, a);
    }

    pub fn fill_rect_alpha(&mut self, x: i32, y: i32, w: i32, h: i32, r: u8, g: u8, b: u8, a: u8) {
        if a == 0 || w <= 0 || h <= 0 {
            return;
        }
        let x0 = x.max(0) as u32;
        let y0 = y.max(0) as u32;
        let x1 = (x + w).min(self.width as i32).max(0) as u32;
        let y1 = (y + h).min(self.height as i32).max(0) as u32;
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let stride = (self.width as usize) * 4;
        let row_start = (x0 as usize) * 4;
        let row_end = (x1 as usize) * 4;
        if a == 255 {
            let px = [r, g, b, 255];
            for py in y0..y1 {
                let off = (py as usize) * stride;
                for chunk in self.data[off + row_start..off + row_end].chunks_exact_mut(4) {
                    chunk.copy_from_slice(&px);
                }
            }
            return;
        }
        let sa = a as u32;
        let inv_sa = 255 - sa;
        let sr = r as u32 * sa;
        let sg = g as u32 * sa;
        let sb = b as u32 * sa;
        let raw_px = [r, g, b, a];
        for py in y0..y1 {
            let off = (py as usize) * stride;
            for chunk in self.data[off + row_start..off + row_end].chunks_exact_mut(4) {
                let da = chunk[3] as u32;
                if da == 0 {
                    chunk.copy_from_slice(&raw_px);
                } else if da == 255 {
                    let rx = sr + chunk[0] as u32 * inv_sa + 128;
                    let gx = sg + chunk[1] as u32 * inv_sa + 128;
                    let bx = sb + chunk[2] as u32 * inv_sa + 128;
                    chunk[0] = ((rx + (rx >> 8)) >> 8) as u8;
                    chunk[1] = ((gx + (gx >> 8)) >> 8) as u8;
                    chunk[2] = ((bx + (bx >> 8)) >> 8) as u8;
                } else {
                    let da_t = da * inv_sa + 128;
                    let da_inv = (da_t + (da_t >> 8)) >> 8;
                    let out_a = sa + da_inv;
                    if out_a > 0 {
                        chunk[0] = ((sr + chunk[0] as u32 * da_inv) / out_a).min(255) as u8;
                        chunk[1] = ((sg + chunk[1] as u32 * da_inv) / out_a).min(255) as u8;
                        chunk[2] = ((sb + chunk[2] as u32 * da_inv) / out_a).min(255) as u8;
                        chunk[3] = out_a.min(255) as u8;
                    }
                }
            }
        }
    }

    fn set_pixel(&mut self, x: i32, y: i32, r: u8, g: u8, b: u8, a: u8) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let didx = ((y as u32 * self.width + x as u32) * 4) as usize;
        self.data[didx] = r;
        self.data[didx + 1] = g;
        self.data[didx + 2] = b;
        self.data[didx + 3] = a;
    }

    fn lerp_rgba(a: [u8; 4], b: [u8; 4], t: f32) -> [u8; 4] {
        let u = t.clamp(0.0, 1.0);
        let mix = |ca: u8, cb: u8| -> u8 {
            ((ca as f32) + ((cb as f32) - (ca as f32)) * u)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        [mix(a[0], b[0]), mix(a[1], b[1]), mix(a[2], b[2]), mix(a[3], b[3])]
    }

    /// Draws an anti-aliased rounded glass box with vertical fill gradient, gradient border, shadow/glow, and inner specular rim.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_aa_rounded_box(
        &mut self,
        rect: (f32, f32, f32, f32),
        radius: f32,
        top_rgba: [u8; 4],
        bot_rgba: [u8; 4],
        border_w: f32,
        border_l_rgba: [u8; 4],
        border_r_rgba: [u8; 4],
        shadow_blur: f32,
        shadow_off_y: f32,
        shadow_rgba: [u8; 4],
        inner_hi_alpha: u8,
    ) {
        let (x0, y0, x1, y1) = rect;
        let has_shadow = shadow_blur > 0.1 && shadow_rgba[3] > 0;
        let pad = if has_shadow {
            shadow_blur.max(2.0) + shadow_off_y.abs() + 2.0
        } else {
            1.0
        };
        let min_x = ((x0 - pad).floor() as i32).max(0);
        let min_y = ((y0 - pad).floor() as i32).max(0);
        let max_x = ((x1 + pad).ceil() as i32).min(self.width as i32);
        let max_y = ((y1 + pad).ceil() as i32).min(self.height as i32);
        if min_x >= max_x || min_y >= max_y {
            return;
        }
        let inv_w = 1.0 / (x1 - x0).max(1.0);
        let inv_h = 1.0 / (y1 - y0).max(1.0);
        let bw = border_w.max(0.0);
        let hx_full = ((x1 - x0) * 0.5).max(0.5);
        let hy_full = ((y1 - y0) * 0.5).max(0.5);
        let r_clamped = radius.clamp(0.0, hx_full.min(hy_full));
        let cx_box = (x0 + x1) * 0.5;
        let cy_box = (y0 + y1) * 0.5;
        let hx_in = hx_full - r_clamped;
        let hy_in = hy_full - r_clamped;
        let margin = bw + if inner_hi_alpha > 0 { 2.6 } else { 0.6 };
        let corner_margin = r_clamped.max(margin);
        let flat_fill = top_rgba == bot_rgba;
        let flat_border = border_l_rgba == border_r_rgba;
        let stride = (self.width as usize) * 4;

        for py in min_y..max_y {
            let row_off = (py as usize) * stride;
            let cy = py as f32 + 0.5;
            let ty = ((cy - y0) * inv_h).clamp(0.0, 1.0);
            let fill_c = if flat_fill {
                top_rgba
            } else {
                Self::lerp_rgba(top_rgba, bot_rgba, ty)
            };
            let qy = (cy - cy_box).abs() - hy_in;
            let qy_pos_sq = if qy > 0.0 { qy * qy } else { 0.0 };
            let (qy_sh, qy_sh_pos_sq) = if has_shadow {
                let q = (cy - shadow_off_y - cy_box).abs() - hy_in;
                (q, if q > 0.0 { q * q } else { 0.0 })
            } else {
                (0.0, 0.0)
            };

            // Compute bit-exact interior scanline [span_x0..span_x1] where sd <= -margin:
            // card_cov == 1.0, shadow skipped, specular rim skipped, border_cov == 0.0.
            let (span_x0, span_x1) = if cy >= y0 + corner_margin && cy <= y1 - corner_margin {
                let s0 = ((x0 + margin - 0.5).ceil() as i32).clamp(min_x, max_x);
                let s1 = ((x1 - margin - 0.5).floor() as i32 + 1).clamp(s0, max_x);
                (s0, s1)
            } else if cy >= y0 + margin && cy <= y1 - margin {
                let s0 = ((x0 + corner_margin - 0.5).ceil() as i32).clamp(min_x, max_x);
                let s1 = ((x1 - corner_margin - 0.5).floor() as i32 + 1).clamp(s0, max_x);
                (s0, s1)
            } else {
                (max_x, max_x)
            };

            let mut px = min_x;
            while px < max_x {
                if px == span_x0 && span_x1 > span_x0 {
                    if fill_c[3] > 0 {
                        self.fill_rect_alpha(
                            span_x0,
                            py,
                            span_x1 - span_x0,
                            1,
                            fill_c[0],
                            fill_c[1],
                            fill_c[2],
                            fill_c[3],
                        );
                    }
                    px = span_x1;
                    continue;
                }
                let cx = px as f32 + 0.5;
                let qx = (cx - cx_box).abs() - hx_in;
                let sd = if qx > 0.0 && qy > 0.0 {
                    (qx * qx + qy_pos_sq).sqrt() - r_clamped
                } else {
                    qx.max(qy) - r_clamped
                };
                let card_cov = (0.5 - sd).clamp(0.0, 1.0);
                let didx = row_off + (px as usize) * 4;

                if has_shadow && card_cov < 1.0 {
                    let sd_sh = if qx > 0.0 && qy_sh > 0.0 {
                        (qx * qx + qy_sh_pos_sq).sqrt() - r_clamped
                    } else {
                        qx.max(qy_sh) - r_clamped
                    };
                    if sd_sh < shadow_blur {
                        let t = (1.0 - (sd_sh.max(0.0) / shadow_blur)).clamp(0.0, 1.0);
                        let sa = ((t * t * (shadow_rgba[3] as f32) * (1.0 - card_cov)).round())
                            .clamp(0.0, 255.0) as u8;
                        if sa > 0 {
                            self.blend_at_offset(didx, shadow_rgba[0], shadow_rgba[1], shadow_rgba[2], sa);
                        }
                    }
                }

                if card_cov <= 0.0 {
                    px += 1;
                    continue;
                }
                let fa = ((fill_c[3] as f32) * card_cov).round().clamp(0.0, 255.0) as u8;
                if fa > 0 {
                    self.blend_at_offset(didx, fill_c[0], fill_c[1], fill_c[2], fa);
                }

                let inner_sd = sd + bw;
                if inner_hi_alpha > 0 && inner_sd <= 0.0 && inner_sd >= -2.4 {
                    let rim = (1.0 - ((-inner_sd) / 2.4)).clamp(0.0, 1.0);
                    let top_fade = (1.0 - ty * 1.45).clamp(0.0, 1.0);
                    let ha = ((inner_hi_alpha as f32) * rim * top_fade).round().clamp(0.0, 255.0) as u8;
                    if ha > 0 {
                        self.blend_at_offset(didx, 255, 255, 255, ha);
                    }
                }

                if border_w > 0.0 {
                    let inside_cov = (0.5 - inner_sd).clamp(0.0, 1.0);
                    let border_cov = (card_cov - inside_cov).clamp(0.0, 1.0);
                    if border_cov > 0.0 {
                        let bc = if flat_border {
                            border_l_rgba
                        } else {
                            let tx = ((cx - x0) * inv_w).clamp(0.0, 1.0);
                            Self::lerp_rgba(border_l_rgba, border_r_rgba, tx * 0.72 + ty * 0.28)
                        };
                        let ba = ((bc[3] as f32) * border_cov).round().clamp(0.0, 255.0) as u8;
                        if ba > 0 {
                            self.blend_at_offset(didx, bc[0], bc[1], bc[2], ba);
                        }
                    }
                }
                px += 1;
            }
        }
    }

    fn dist_to_segment(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len_sq = dx * dx + dy * dy;
        if len_sq <= 1e-6 {
            return ((px - x0).powi(2) + (py - y0).powi(2)).sqrt();
        }
        let t = (((px - x0) * dx + (py - y0) * dy) / len_sq).clamp(0.0, 1.0);
        let proj_x = x0 + dx * t;
        let proj_y = y0 + dy * t;
        ((px - proj_x).powi(2) + (py - proj_y).powi(2)).sqrt()
    }

    /// Draws an anti-aliased triangular speech-balloon pointer seamlessly fused into the card edge.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_aa_tail_pointer(
        &mut self,
        card_rect: (f32, f32, f32, f32),
        side_right_edge: bool,
        tip_y: f32,
        tail_w: f32,
        tail_half_h: f32,
        fill_rgba: [u8; 4],
        border_w: f32,
        border_rgba: [u8; 4],
    ) {
        let (x0, _y0, x1, _y1) = card_rect;
        let base_x = if side_right_edge { x1 } else { x0 };
        let inner_x = if side_right_edge {
            x1 - border_w - 1.5
        } else {
            x0 + border_w + 1.5
        };
        let tip_x = if side_right_edge {
            x1 + tail_w
        } else {
            x0 - tail_w
        };
        let top_y = tip_y - tail_half_h;
        let bot_y = tip_y + tail_half_h;

        let min_x = (base_x.min(tip_x).min(inner_x).floor() as i32 - 2).max(0);
        let max_x = (base_x.max(tip_x).max(inner_x).ceil() as i32 + 2).min(self.width as i32);
        let min_y = ((top_y - border_w).floor() as i32 - 2).max(0);
        let max_y = ((bot_y + border_w).ceil() as i32 + 2).min(self.height as i32);

        let min_span = tail_w.max(1.0);
        for py in min_y..max_y {
            let cy = py as f32 + 0.5;
            for px in min_x..max_x {
                let cx = px as f32 + 0.5;
                let span_from_base = if side_right_edge {
                    cx - base_x
                } else {
                    base_x - cx
                };
                if span_from_base < -(border_w + 2.6) || span_from_base > tail_w + 1.0 {
                    continue;
                }
                let t = (span_from_base.max(0.0) / min_span).clamp(0.0, 1.0);
                let allowed_half_h = tail_half_h * (1.0 - t);
                let dy = (cy - tip_y).abs();
                if span_from_base < 0.0 {
                    // Seamlessly open the card border across the tail mouth without double-darkening fill
                    if dy <= (tail_half_h - border_w * 0.65).max(1.0) {
                        self.set_pixel(px, py, fill_rgba[0], fill_rgba[1], fill_rgba[2], fill_rgba[3]);
                    }
                    continue;
                }
                let d_edge = Self::dist_to_segment(cx, cy, base_x, top_y, tip_x, tip_y)
                    .min(Self::dist_to_segment(cx, cy, tip_x, tip_y, base_x, bot_y));
                let inside = dy <= allowed_half_h;
                let fill_cov = if inside {
                    1.0
                } else {
                    (0.5 - (dy - allowed_half_h)).clamp(0.0, 1.0)
                };
                if fill_cov > 0.0 {
                    let fa = ((fill_rgba[3] as f32) * fill_cov).round().clamp(0.0, 255.0) as u8;
                    self.blend_pixel(px, py, fill_rgba[0], fill_rgba[1], fill_rgba[2], fa);
                }
                if border_w > 0.0 && d_edge <= border_w + 0.5 {
                    let bcov = (border_w + 0.5 - d_edge).clamp(0.0, 1.0);
                    let ba = ((border_rgba[3] as f32) * bcov).round().clamp(0.0, 255.0) as u8;
                    if ba > 0 {
                        self.blend_pixel(px, py, border_rgba[0], border_rgba[1], border_rgba[2], ba);
                    }
                }
            }
        }
    }

    /// Draws an anti-aliased radially shaded circle with exact scanline chord bounds.
    pub fn draw_aa_circle(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        inner_rgba: [u8; 4],
        outer_rgba: [u8; 4],
    ) {
        if radius <= 0.1 {
            return;
        }
        let max_r = radius + 0.5;
        let max_r_sq = max_r * max_r;
        let inv_r = 1.0 / radius;
        let flat_col = inner_rgba == outer_rgba;
        let min_y = ((cy - max_r).floor() as i32).max(0);
        let max_y = ((cy + max_r).ceil() as i32).min(self.height as i32);
        let w_i32 = self.width as i32;
        let stride = (self.width as usize) * 4;
        for py in min_y..max_y {
            let dy = (py as f32 + 0.5) - cy;
            let dy_sq = dy * dy;
            if dy_sq >= max_r_sq {
                continue;
            }
            let dx_span = (max_r_sq - dy_sq).sqrt();
            let row_min_x = ((cx - dx_span).floor() as i32).max(0);
            let row_max_x = ((cx + dx_span).ceil() as i32).min(w_i32);
            let row_off = (py as usize) * stride;
            for px in row_min_x..row_max_x {
                let dx = (px as f32 + 0.5) - cx;
                let d_sq = dx * dx + dy_sq;
                if d_sq >= max_r_sq {
                    continue;
                }
                let d = d_sq.sqrt();
                let cov = (max_r - d).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let col = if flat_col {
                    inner_rgba
                } else {
                    Self::lerp_rgba(inner_rgba, outer_rgba, (d * inv_r).clamp(0.0, 1.0))
                };
                let a = ((col[3] as f32) * cov).round().clamp(0.0, 255.0) as u8;
                if a > 0 {
                    self.blend_at_offset(row_off + (px as usize) * 4, col[0], col[1], col[2], a);
                }
            }
        }
    }

    /// Draws an anti-aliased line segment with rounded caps.
    pub fn draw_aa_segment(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        thickness: f32,
        rgba: [u8; 4],
    ) {
        let half_t = (thickness * 0.5).max(0.4);
        let max_d = half_t + 0.5;
        let max_d_sq = max_d * max_d;
        let pad = half_t + 1.5;
        let min_x = ((x0.min(x1) - pad).floor() as i32).max(0);
        let max_x = ((x0.max(x1) + pad).ceil() as i32).min(self.width as i32);
        let min_y = ((y0.min(y1) - pad).floor() as i32).max(0);
        let max_y = ((y0.max(y1) + pad).ceil() as i32).min(self.height as i32);
        let seg_dx = x1 - x0;
        let seg_dy = y1 - y0;
        let len_sq = seg_dx * seg_dx + seg_dy * seg_dy;
        let inv_len_sq = if len_sq > 1e-6 { 1.0 / len_sq } else { 0.0 };
        for py in min_y..max_y {
            let y = py as f32 + 0.5;
            let py0 = y - y0;
            for px in min_x..max_x {
                let x = px as f32 + 0.5;
                let px0 = x - x0;
                let d_sq = if inv_len_sq == 0.0 {
                    px0 * px0 + py0 * py0
                } else {
                    let t = ((px0 * seg_dx + py0 * seg_dy) * inv_len_sq).clamp(0.0, 1.0);
                    let rx = px0 - seg_dx * t;
                    let ry = py0 - seg_dy * t;
                    rx * rx + ry * ry
                };
                if d_sq >= max_d_sq {
                    continue;
                }
                let cov = (max_d - d_sq.sqrt()).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let a = ((rgba[3] as f32) * cov).round().clamp(0.0, 255.0) as u8;
                    if a > 0 {
                        self.blend_pixel(px, py, rgba[0], rgba[1], rgba[2], a);
                    }
                }
            }
        }
    }

    /// Scales horizontally to `new_w` while vertically preserving top/bottom caps via 3-slice scaling.
    pub fn resized_three_slice_v(&self, new_w: u32, new_h: u32, cap_ratio: f32) -> Self {
        let nw = new_w.max(1);
        let nh = new_h.max(1);
        let horiz = self.resized(nw, self.height);
        if nh == horiz.height || horiz.height < 12 || nh < 12 {
            return horiz.resized(nw, nh);
        }
        let max_cap = (horiz.height / 2 - 2).min(nh / 2);
        let cap = ((horiz.height as f32) * cap_ratio.clamp(0.05, 0.42))
            .round()
            .max(2.0) as u32;
        let cap = cap.min(max_cap);
        if cap < 2 {
            return horiz.resized(nw, nh);
        }
        let Some(img) = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(
            horiz.width,
            horiz.height,
            &horiz.data[..],
        ) else {
            return horiz.resized(nw, nh);
        };
        let src_mid_h = horiz.height - cap * 2;
        let dst_mid_h = nh.saturating_sub(cap * 2);

        let mut out = Self::new_transparent(nw, nh);
        let row_bytes = (nw as usize) * 4;
        let cap_bytes = (cap as usize) * row_bytes;
        out.data[..cap_bytes].copy_from_slice(&horiz.data[..cap_bytes]);
        if dst_mid_h > 0 && src_mid_h > 0 {
            let mid_view = image::imageops::crop_imm(&img, 0, cap, nw, src_mid_h);
            let mid_scaled = image::imageops::resize(
                &*mid_view,
                nw,
                dst_mid_h,
                image::imageops::FilterType::CatmullRom,
            );
            let mid_bytes = (dst_mid_h as usize) * row_bytes;
            let dst_mid_off = cap_bytes;
            out.data[dst_mid_off..dst_mid_off + mid_bytes]
                .copy_from_slice(&mid_scaled.as_raw()[..mid_bytes]);
        }
        let bot_src_off = ((horiz.height - cap) as usize) * row_bytes;
        let bot_dst_off = ((nh - cap) as usize) * row_bytes;
        out.data[bot_dst_off..bot_dst_off + cap_bytes]
            .copy_from_slice(&horiz.data[bot_src_off..bot_src_off + cap_bytes]);
        out
    }

    pub fn save_png(&self, path: &Path) -> Result<(), String> {
        let expected = (self.width as usize)
            .saturating_mul(self.height as usize)
            .saturating_mul(4);
        if self.data.len() != expected {
            return Err("Invalid RGBA buffer dimensions".to_string());
        }
        let file = fs::File::create(path).map_err(|e| e.to_string())?;
        let writer = std::io::BufWriter::with_capacity(64 * 1024, file);
        let encoder = image::codecs::png::PngEncoder::new_with_quality(
            writer,
            image::codecs::png::CompressionType::Fast,
            image::codecs::png::FilterType::Sub,
        );
        image::ImageEncoder::write_image(
            encoder,
            &self.data,
            self.width,
            self.height,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| e.to_string())
    }
}

pub fn decode_ukagaka_bytes(buf: &[u8]) -> String {
    let head = String::from_utf8_lossy(&buf[..buf.len().min(512)]);
    for line in head.lines() {
        let trimmed = line.trim_start();
        if trimmed.len() > 7 && trimmed.as_bytes()[..7].eq_ignore_ascii_case(b"charset") {
            let rest = trimmed[7..].trim_start();
            if let Some(after_comma) = rest.strip_prefix(',') {
                let cs = after_comma.trim().to_ascii_lowercase();
                if matches!(
                    cs.as_str(),
                    "shift_jis" | "shift-jis" | "sjis" | "cp932" | "windows-31j"
                ) {
                    let (decoded, _, _) = SHIFT_JIS.decode(buf);
                    return decoded.into_owned();
                }
                if matches!(cs.as_str(), "utf-8" | "utf8") {
                    return String::from_utf8_lossy(buf)
                        .trim_start_matches('\u{feff}')
                        .to_string();
                }
                break;
            }
        }
    }
    if let Ok(s) = std::str::from_utf8(buf) {
        return s.trim_start_matches('\u{feff}').to_string();
    }
    let (decoded, _, _) = SHIFT_JIS.decode(buf);
    decoded.into_owned()
}

fn open_image_guessed(path: &Path) -> Option<image::DynamicImage> {
    let file = fs::File::open(path).ok()?;
    let reader = std::io::BufReader::with_capacity(64 * 1024, file);
    image::ImageReader::new(reader)
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()
}

pub fn find_companion_pna(png_path: &Path, explicit_pna: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit_pna {
        if p.is_file() {
            return Some(p.to_path_buf());
        }
    }
    let lower = png_path.with_extension("pna");
    if lower.is_file() {
        return Some(lower);
    }
    let upper = png_path.with_extension("PNA");
    if upper.is_file() {
        return Some(upper);
    }
    let stem = png_path.file_stem()?.to_str()?;
    let target_name = format!("{stem}.pna");
    let parent = png_path.parent()?;
    if let Ok(rd) = fs::read_dir(parent) {
        for ent in rd.filter_map(|e| e.ok()) {
            let fname = ent.file_name();
            if fname.to_string_lossy().eq_ignore_ascii_case(&target_name) {
                let p = ent.path();
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

pub fn load_ukagaka_rgba(png_path: &Path, pna_path: Option<&Path>) -> Option<RgbaBitmap> {
    load_ukagaka_rgba_opts(png_path, pna_path, None, false)
}

pub fn load_ukagaka_rgba_opts(
    png_path: &Path,
    pna_path: Option<&Path>,
    use_self_alpha: Option<bool>,
    raw_asis: bool,
) -> Option<RgbaBitmap> {
    load_ukagaka_rgba_with_pna_scan(png_path, pna_path, use_self_alpha, raw_asis, true)
}

pub fn load_ukagaka_rgba_with_pna_scan(
    png_path: &Path,
    pna_path: Option<&Path>,
    use_self_alpha: Option<bool>,
    raw_asis: bool,
    allow_pna_dir_scan: bool,
) -> Option<RgbaBitmap> {
    let raw_im = open_image_guessed(png_path)?;
    let has_native_alpha = raw_im.color().has_alpha();
    let (w, h) = raw_im.dimensions();
    let mut data = raw_im.into_rgba8().into_raw();

    if raw_asis {
        return Some(RgbaBitmap { width: w, height: h, data });
    }

    let resolved_pna = if allow_pna_dir_scan {
        find_companion_pna(png_path, pna_path)
    } else {
        pna_path.filter(|p| p.is_file()).map(Path::to_path_buf)
    };
    if let Some(pna) = resolved_pna {
        if let Some(pna_im) = open_image_guessed(&pna) {
            if pna_im.dimensions() == (w, h) {
                let gray = pna_im.into_luma8();
                for (i, alpha_px) in gray.as_raw().iter().enumerate() {
                    data[i * 4 + 3] = *alpha_px;
                }
                return Some(RgbaBitmap { width: w, height: h, data });
            }
        }
    }

    let has_effective_alpha = use_self_alpha != Some(false)
        && has_native_alpha
        && data.chunks_exact(4).any(|px| px[3] < 255);
    if has_effective_alpha {
        return Some(RgbaBitmap { width: w, height: h, data });
    }

    if w == 0 || h == 0 || data.len() < 4 {
        return Some(RgbaBitmap { width: w, height: h, data });
    }

    let (kr, kg, kb) = (data[0], data[1], data[2]);
    for px in data.chunks_exact_mut(4) {
        if px[0] == kr && px[1] == kg && px[2] == kb {
            px[3] = 0;
        }
    }
    Some(RgbaBitmap { width: w, height: h, data })
}

fn int_safe(val: Option<&str>, default: i32) -> i32 {
    val.and_then(|s| s.trim().parse::<i32>().ok()).unwrap_or(default)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindGroupDef {
    pub scope: u8,
    pub bind_id: i32,
    pub category: String,
    pub name: String,
    pub default_on: bool,
}

#[derive(Debug, Clone)]
pub struct ShellDescript {
    pub name: String,
    pub ghost_name: String,
    pub sakura_name: String,
    pub kero_name: String,
    pub sakura_balloon_offsetx: i32,
    pub sakura_balloon_offsety: i32,
    pub kero_balloon_offsetx: i32,
    pub kero_balloon_offsety: i32,
    pub sakura_balloon_alignment: String,
    pub kero_balloon_alignment: String,
    pub display_scale: f64,
    pub use_self_alpha: Option<bool>,
    pub bind_groups: Vec<BindGroupDef>,
}

impl Default for ShellDescript {
    fn default() -> Self {
        Self {
            name: "マスター".to_string(),
            ghost_name: String::new(),
            sakura_name: "さくら".to_string(),
            kero_name: "うにゅう".to_string(),
            sakura_balloon_offsetx: 10,
            sakura_balloon_offsety: 60,
            kero_balloon_offsetx: 0,
            kero_balloon_offsety: 160,
            sakura_balloon_alignment: "none".to_string(),
            kero_balloon_alignment: "none".to_string(),
            display_scale: 1.0,
            use_self_alpha: None,
            bind_groups: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollisionRect {
    pub cid: i32,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct SurfaceElement {
    pub eid: i32,
    pub method: String,
    pub filename: String,
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone)]
pub struct SerikoPattern {
    pub index: i32,
    pub method: String,
    pub surface_id: i32,
    pub delay_ms: u64,
    pub offset_x: i32,
    pub offset_y: i32,
    pub alt_ids: Vec<i32>,
}

#[derive(Debug, Clone)]
pub struct SerikoAnimation {
    pub aid: i32,
    pub interval: String,
    pub patterns: Vec<SerikoPattern>,
}

#[derive(Debug, Clone)]
pub struct SurfaceDef {
    pub sid: i32,
    pub image_path: Option<PathBuf>,
    pub pna_path: Option<PathBuf>,
    pub elements: Vec<SurfaceElement>,
    pub collisions: Vec<CollisionRect>,
    pub animations: Vec<SerikoAnimation>,
    pub sakura_balloon_offsetx: Option<i32>,
    pub sakura_balloon_offsety: Option<i32>,
    pub kero_balloon_offsetx: Option<i32>,
    pub kero_balloon_offsety: Option<i32>,
}

impl SurfaceDef {
    pub fn new(sid: i32) -> Self {
        Self {
            sid,
            image_path: None,
            pna_path: None,
            elements: Vec::new(),
            collisions: Vec::new(),
            animations: Vec::new(),
            sakura_balloon_offsetx: None,
            sakura_balloon_offsety: None,
            kero_balloon_offsetx: None,
            kero_balloon_offsety: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ShellManifest {
    pub shell_id: String,
    pub dir_path: PathBuf,
    pub descript: ShellDescript,
    pub surfaces: BTreeMap<i32, SurfaceDef>,
    pub sakura_aliases: HashMap<i32, Vec<i32>>,
    pub kero_aliases: HashMap<i32, Vec<i32>>,
    size_cache: HashMap<i32, Option<(u32, u32)>>,
    opaque_height_cache: HashMap<i32, Option<i32>>,
    overlay_ids_cache: Option<HashSet<i32>>,
    has_pna_files: bool,
}

impl ShellManifest {
    fn opaque_bbox_height(&mut self, sid: i32) -> Option<i32> {
        if let Some(cached) = self.opaque_height_cache.get(&sid) {
            return *cached;
        }
        let h = self
            .compose_base_rgba(sid)
            .and_then(|bmp| bmp.opaque_bbox().map(|(_, y0, _, y1)| y1 - y0));
        self.opaque_height_cache.insert(sid, h);
        h
    }

    pub fn surface_size(&mut self, sid: i32) -> Option<(u32, u32)> {
        if let Some(cached) = self.size_cache.get(&sid) {
            return *cached;
        }
        let mut sz: Option<(u32, u32)> = None;
        if let Some(sdef) = self.surfaces.get(&sid) {
            if sdef.elements.is_empty() {
                if let Some(ref p) = sdef.image_path {
                    if let Ok(dims) = image::image_dimensions(p) {
                        sz = Some(dims);
                    }
                }
            }
        }
        if sz.is_none() {
            if let Some(img) = self.compose_base_rgba(sid) {
                sz = Some((img.width, img.height));
            }
        }
        self.size_cache.insert(sid, sz);
        sz
    }

    fn is_overlay_surface(&mut self, sid: i32) -> bool {
        if self.overlay_ids_cache.is_none() {
            let mut alias_targets = HashSet::new();
            for targets in self.sakura_aliases.values().chain(self.kero_aliases.values()) {
                for &t in targets {
                    alias_targets.insert(t);
                }
            }
            let mut overlays = HashSet::new();
            for sdef in self.surfaces.values() {
                for anim in &sdef.animations {
                    for pat in &anim.patterns {
                        if pat.surface_id < 0
                            || matches!(pat.method.as_str(), "base" | "move" | "alternativestart")
                        {
                            continue;
                        }
                        if pat.surface_id == 0
                            || pat.surface_id == 10
                            || alias_targets.contains(&pat.surface_id)
                        {
                            continue;
                        }
                        if pat.surface_id >= 100 || pat.offset_x != 0 || pat.offset_y != 0 {
                            overlays.insert(pat.surface_id);
                        }
                    }
                }
            }
            self.overlay_ids_cache = Some(overlays);
        }
        self.overlay_ids_cache
            .as_ref()
            .is_some_and(|c| c.contains(&sid))
    }

    pub fn is_full_pose_for_scope(
        &mut self,
        scope: Scope,
        sid: i32,
        allow_explicit_alias: bool,
    ) -> bool {
        if !self.surfaces.contains_key(&sid) {
            return false;
        }
        if (scope == Scope::Sakura && sid == 0) || (scope == Scope::Kero && sid == 10) {
            return true;
        }
        if scope == Scope::Kero && (0..=9).contains(&sid) {
            return false;
        }
        if scope == Scope::Sakura && (10..=19).contains(&sid) {
            return false;
        }
        if !allow_explicit_alias && self.is_overlay_surface(sid) {
            return false;
        }

        let Some(sz) = self.surface_size(sid) else {
            return false;
        };
        let ref_sid = if scope == Scope::Kero && self.surfaces.contains_key(&10) {
            10
        } else {
            0
        };
        if let Some(ref_sz) = self.surface_size(ref_sid) {
            if (sz.0 as f64) < (ref_sz.0 as f64) * 0.45 || (sz.1 as f64) < (ref_sz.1 as f64) * 0.45 {
                return false;
            }
        }
        // Reject canvas-padded partial overlays (eye/mouth patches >= 100) whose opaque height is small.
        if !allow_explicit_alias && sid >= 100 {
            match (self.opaque_bbox_height(sid), self.opaque_bbox_height(ref_sid)) {
                (Some(oh), Some(ref_oh)) if (oh as f64) >= (ref_oh as f64) * 0.45 => {}
                _ => return false,
            }
        }
        if (0..=9).contains(&sid) {
            return scope == Scope::Sakura;
        }
        if (10..=19).contains(&sid) {
            return scope == Scope::Kero;
        }

        let mut kero_alias_ids: HashSet<i32> = self.kero_aliases.keys().copied().collect();
        for ts in self.kero_aliases.values() {
            for &t in ts {
                kero_alias_ids.insert(t);
            }
        }
        let s0_sz = self.surface_size(0);
        let s10_sz = self.surface_size(10);
        let is_kero_extra = kero_alias_ids.contains(&sid)
            || matches!((s0_sz, s10_sz), (Some(a), Some(b)) if a != b && sz == b);
        if scope == Scope::Kero {
            is_kero_extra
        } else {
            !is_kero_extra
        }
    }

    pub fn valid_surface_ids(&mut self, scope: Scope, max_id: i32) -> Vec<i32> {
        let candidate_ids: Vec<i32> = self
            .surfaces
            .keys()
            .copied()
            .filter(|&sid| (0..=max_id).contains(&sid))
            .collect();
        let mut valid = BTreeSet::new();
        for sid in candidate_ids {
            if self.is_full_pose_for_scope(scope, sid, false) {
                valid.insert(sid);
            }
        }
        let alias_entries: Vec<(i32, Vec<i32>)> = match scope {
            Scope::Kero => self.kero_aliases.iter().map(|(&k, v)| (k, v.clone())).collect(),
            Scope::Sakura => self.sakura_aliases.iter().map(|(&k, v)| (k, v.clone())).collect(),
        };
        for (k, targets) in alias_entries {
            if !(0..=max_id).contains(&k) {
                continue;
            }
            if scope == Scope::Kero && k < 10 {
                continue;
            }
            if scope == Scope::Sakura && (10..=19).contains(&k) {
                continue;
            }
            if targets
                .into_iter()
                .any(|t| self.is_full_pose_for_scope(scope, t, true))
            {
                valid.insert(k);
            }
        }
        if valid.is_empty() {
            if scope == Scope::Kero && self.surfaces.contains_key(&10) {
                return vec![10];
            }
            if self.surfaces.contains_key(&0) {
                return vec![0];
            }
        }
        valid.into_iter().collect()
    }

    pub fn resolve_surface_id(&mut self, scope: Scope, requested_id: i32) -> i32 {
        let alias_targets = match scope {
            Scope::Kero => self.kero_aliases.get(&requested_id).cloned(),
            Scope::Sakura => self.sakura_aliases.get(&requested_id).cloned(),
        };
        if let Some(targets) = alias_targets {
            let mut cands = Vec::new();
            for cand in targets {
                if self.is_full_pose_for_scope(scope, cand, true) {
                    cands.push(cand);
                }
            }
            if !cands.is_empty() {
                let mut rng = rand::thread_rng();
                if let Some(&picked) = cands.choose(&mut rng) {
                    return picked;
                }
            }
        }

        if self.is_full_pose_for_scope(scope, requested_id, false) {
            return requested_id;
        }

        if scope == Scope::Kero {
            if (0..=9).contains(&requested_id) {
                if matches!(requested_id, 1 | 2 | 4 | 7 | 9)
                    && self.is_full_pose_for_scope(Scope::Kero, 11, false)
                {
                    return 11;
                }
                if matches!(requested_id, 3 | 5 | 6 | 8) {
                    if self.is_full_pose_for_scope(Scope::Kero, 12, false) {
                        return 12;
                    }
                    if requested_id == 8 && self.is_full_pose_for_scope(Scope::Kero, 11, false) {
                        return 11;
                    }
                }
            }
            if self.surfaces.contains_key(&10) {
                return 10;
            }
            if let Some(&first_kero) = self.surfaces.keys().find(|&&s| (10..=19).contains(&s)) {
                return first_kero;
            }
            return 0;
        }

        if (10..=19).contains(&requested_id) {
            let mapped = requested_id - 10;
            if self.sakura_aliases.contains_key(&mapped)
                || self.is_full_pose_for_scope(Scope::Sakura, mapped, false)
            {
                return self.resolve_surface_id(Scope::Sakura, mapped);
            }
        }
        0
    }

    pub fn compose_base_rgba(&self, sid: i32) -> Option<RgbaBitmap> {
        let sdef = self.surfaces.get(&sid)?;
        let mut canvas: Option<RgbaBitmap> = None;

        if !sdef.elements.is_empty() {
            let sorted_owned;
            let elems: &[SurfaceElement] =
                if sdef.elements.windows(2).all(|w| w[0].eid <= w[1].eid) {
                    &sdef.elements
                } else {
                    let mut v = sdef.elements.clone();
                    v.sort_by_key(|e| e.eid);
                    sorted_owned = v;
                    &sorted_owned
                };
            for elem in elems {
                let rel = elem.filename.replace('\\', "/");
                let epath = self.dir_path.join(rel);
                if !epath.is_file() {
                    continue;
                }
                let raw_asis = elem.method == "asis";
                let layer = load_ukagaka_rgba_with_pna_scan(
                    &epath,
                    None,
                    self.descript.use_self_alpha,
                    raw_asis,
                    self.has_pna_files,
                )?;
                let ox = elem.x.max(0) as u32;
                let oy = elem.y.max(0) as u32;
                let need_w = (ox + layer.width).max(1);
                let need_h = (oy + layer.height).max(1);
                let is_replace = elem.method == "replace";
                match canvas.as_mut() {
                    None => {
                        if ox == 0 && oy == 0 {
                            canvas = Some(layer);
                        } else {
                            let mut c = RgbaBitmap::new_transparent(need_w, need_h);
                            if is_replace {
                                c.replace_rect(&layer, ox as i32, oy as i32);
                            } else {
                                c.alpha_composite(&layer, ox as i32, oy as i32);
                            }
                            canvas = Some(c);
                        }
                    }
                    Some(c) => {
                        if need_w > c.width || need_h > c.height {
                            let mut expanded = RgbaBitmap::new_transparent(
                                c.width.max(need_w),
                                c.height.max(need_h),
                            );
                            expanded.alpha_composite(c, 0, 0);
                            *c = expanded;
                        }
                        if is_replace {
                            c.replace_rect(&layer, ox as i32, oy as i32);
                        } else {
                            c.alpha_composite(&layer, ox as i32, oy as i32);
                        }
                    }
                }
            }
        }

        if canvas.is_none() {
            if let Some(ref img_path) = sdef.image_path {
                if img_path.is_file() {
                    canvas = load_ukagaka_rgba_with_pna_scan(
                        img_path,
                        sdef.pna_path.as_deref(),
                        self.descript.use_self_alpha,
                        false,
                        self.has_pna_files,
                    );
                }
            }
        }
        canvas
    }

    pub fn effective_bind_groups(&self) -> Vec<BindGroupDef> {
        let mut list = self.descript.bind_groups.clone();
        let mut known_ids: HashSet<i32> = list.iter().map(|b| b.bind_id).collect();
        for sdef in self.surfaces.values() {
            let inferred_scope = if sdef.sid >= 10 && sdef.sid < 100 { 1 } else { 0 };
            for anim in &sdef.animations {
                let is_bind = anim
                    .interval
                    .split(',')
                    .next()
                    .map(|s| s.trim().eq_ignore_ascii_case("bind"))
                    .unwrap_or(false);
                if is_bind && known_ids.insert(anim.aid) {
                    list.push(BindGroupDef {
                        scope: inferred_scope,
                        bind_id: anim.aid,
                        category: "アクセ".to_string(),
                        name: format!("Dress-up #{}", anim.aid),
                        default_on: false,
                    });
                }
            }
        }
        list.sort_by_key(|b| (b.scope, b.bind_id));
        list
    }

    pub fn default_bind_ids(&self) -> Vec<i32> {
        let mut ids: Vec<i32> = self
            .descript
            .bind_groups
            .iter()
            .filter(|b| b.default_on)
            .map(|b| b.bind_id)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    pub fn collect_bind_overlays(&self, sid: i32, active_binds: &[i32]) -> Vec<(i32, i32, RgbaBitmap)> {
        let mut out = Vec::new();
        if active_binds.is_empty() {
            return out;
        }
        let Some(sdef) = self.surfaces.get(&sid) else {
            return out;
        };
        let mut bind_anims: Vec<&SerikoAnimation> = sdef
            .animations
            .iter()
            .filter(|anim| {
                let is_bind = anim
                    .interval
                    .split(',')
                    .next()
                    .map(|s| s.trim().eq_ignore_ascii_case("bind"))
                    .unwrap_or(false);
                is_bind && active_binds.contains(&anim.aid)
            })
            .collect();
        bind_anims.sort_by_key(|a| a.aid);

        for anim in bind_anims {
            let mut pats: Vec<&SerikoPattern> = anim
                .patterns
                .iter()
                .filter(|p| p.surface_id >= 0)
                .collect();
            pats.sort_by_key(|p| p.index);
            let has_zero_delay = pats.iter().any(|p| p.delay_ms == 0);
            for pat in pats {
                if has_zero_delay && pat.delay_ms > 0 {
                    continue;
                }
                if let Some(layer) = self.compose_base_rgba(pat.surface_id) {
                    out.push((pat.offset_x, pat.offset_y, layer));
                }
                if !has_zero_delay {
                    break;
                }
            }
        }
        out
    }

    pub fn compose_surface_rgba(&self, sid: i32, active_binds: &[i32]) -> Option<RgbaBitmap> {
        let mut canvas = self.compose_base_rgba(sid)?;
        for (ox, oy, layer) in self.collect_bind_overlays(sid, active_binds) {
            let need_w = (ox.max(0) as u32 + layer.width).max(canvas.width);
            let need_h = (oy.max(0) as u32 + layer.height).max(canvas.height);
            if need_w > canvas.width || need_h > canvas.height {
                let mut expanded = RgbaBitmap::new_transparent(need_w, need_h);
                expanded.alpha_composite(&canvas, 0, 0);
                canvas = expanded;
            }
            canvas.alpha_composite(&layer, ox, oy);
        }
        Some(canvas)
    }

    pub fn hit_collision(
        &self,
        sid: i32,
        scope: Scope,
        base_bmp: &RgbaBitmap,
        x: i32,
        y: i32,
    ) -> Option<CollisionRect> {
        let mut cols = self
            .surfaces
            .get(&sid)
            .map(|s| s.collisions.clone())
            .unwrap_or_default();
        if cols.is_empty() {
            let base_id = if scope == Scope::Kero { 10 } else { 0 };
            cols = self
                .surfaces
                .get(&base_id)
                .map(|s| s.collisions.clone())
                .unwrap_or_default();
        }
        for col in &cols {
            if x >= col.left && x <= col.right && y >= col.top && y <= col.bottom {
                return Some(col.clone());
            }
        }
        if !base_bmp.is_opaque_at(x, y) {
            return None;
        }
        let (bx0, by0, bx1, by1) = base_bmp.opaque_bbox()?;
        let bh = (by1 - by0).max(1);
        if cols.is_empty() {
            let head_bottom = by0 + ((bh as f64) * 0.38) as i32;
            if y >= by0 && y <= head_bottom {
                return Some(CollisionRect {
                    cid: -1,
                    left: bx0,
                    top: by0,
                    right: bx1,
                    bottom: head_bottom,
                    name: "Head".to_string(),
                });
            }
        } else {
            let has_head = cols.iter().any(|c| {
                let low = c.name.to_ascii_lowercase();
                low.contains("head") || c.name.contains('頭') || c.name.contains('髪')
            });
            if !has_head {
                let face_top = cols
                    .iter()
                    .filter(|c| c.name.to_ascii_lowercase().contains("face"))
                    .map(|c| c.top)
                    .min();
                let head_bottom = face_top
                    .map(|ft| ft - 1)
                    .unwrap_or_else(|| by0 + ((bh as f64) * 0.24) as i32);
                if y >= by0 && y <= head_bottom {
                    return Some(CollisionRect {
                        cid: -1,
                        left: bx0,
                        top: by0,
                        right: bx1,
                        bottom: head_bottom,
                        name: "Head".to_string(),
                    });
                }
            }
        }
        None
    }
}

#[derive(Debug, Clone)]
pub struct StrokeDetector {
    hover_region: String,
    hover_dist: f64,
    hover_last_pt: Option<(f64, f64)>,
    hover_last_raw_pt: Option<(i32, i32)>,
    hover_last_ts: Instant,
}

impl Default for StrokeDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl StrokeDetector {
    pub fn new() -> Self {
        Self {
            hover_region: String::new(),
            hover_dist: 0.0,
            hover_last_pt: None,
            hover_last_raw_pt: None,
            hover_last_ts: Instant::now(),
        }
    }

    pub fn update_at(&mut self, pt: (f64, f64), col: Option<&CollisionRect>, now: Instant) -> Option<String> {
        let raw_i = (pt.0.round() as i32, pt.1.round() as i32);
        if self.hover_last_raw_pt == Some(raw_i) {
            return None;
        }
        self.hover_last_raw_pt = Some(raw_i);

        if let Some(col) = col {
            let elapsed = now.saturating_duration_since(self.hover_last_ts).as_secs_f64();
            if self.hover_region != col.name || elapsed > 0.90 {
                self.hover_region = col.name.clone();
                self.hover_dist = 0.0;
            } else if let Some((lx, ly)) = self.hover_last_pt {
                let step = (pt.0 - lx).hypot(pt.1 - ly);
                self.hover_dist += step.min(65.0);
            }
            self.hover_last_ts = now;
            self.hover_last_pt = Some(pt);
            if self.hover_dist >= 130.0 {
                self.hover_dist = 0.0;
                self.hover_last_pt = None;
                return Some(col.name.clone());
            }
        } else {
            let elapsed = now.saturating_duration_since(self.hover_last_ts).as_secs_f64();
            if elapsed > 0.65 {
                self.hover_region.clear();
                self.hover_dist = 0.0;
                self.hover_last_pt = None;
            } else {
                self.hover_last_pt = Some(pt);
            }
        }
        None
    }

    pub fn clear_if_stale(&mut self, now: Instant) {
        if !self.hover_region.is_empty()
            && now.saturating_duration_since(self.hover_last_ts).as_secs_f64() > 0.65
        {
            self.hover_region.clear();
            self.hover_dist = 0.0;
            self.hover_last_pt = None;
            self.hover_last_raw_pt = None;
        }
    }
}

fn upsert_bind_entry(
    list: &mut Vec<BindGroupDef>,
    scope: u8,
    bind_id: i32,
) -> &mut BindGroupDef {
    if let Some(idx) = list
        .iter()
        .position(|b| b.scope == scope && b.bind_id == bind_id)
    {
        return &mut list[idx];
    }
    list.push(BindGroupDef {
        scope,
        bind_id,
        category: "アクセ".to_string(),
        name: format!("Dress-up #{bind_id}"),
        default_on: false,
    });
    let idx = list.len() - 1;
    &mut list[idx]
}

#[inline]
fn parse_ascii_digits_i32(s: &str) -> Option<i32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<i32>().ok()
}

/// Zero-regex parser for `^(sakura|char0|kero|char1)\.bindgroup(\d+)\.(name|default)$`.
#[inline]
fn parse_bindgroup_key(key: &str) -> Option<(u8, i32, &str)> {
    let (scope, rest) = if let Some(r) = key.strip_prefix("sakura.bindgroup") {
        (0u8, r)
    } else if let Some(r) = key.strip_prefix("char0.bindgroup") {
        (0u8, r)
    } else if let Some(r) = key.strip_prefix("kero.bindgroup") {
        (1u8, r)
    } else if let Some(r) = key.strip_prefix("char1.bindgroup") {
        (1u8, r)
    } else {
        return None;
    };
    let (digits, field) = rest.split_once('.')?;
    if !matches!(field, "name" | "default") {
        return None;
    }
    let bind_id = parse_ascii_digits_i32(digits)?;
    Some((scope, bind_id, field))
}

pub fn parse_descript_txt(text: &str) -> ShellDescript {
    let mut d = ShellDescript::default();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once(',') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        if let Some((scope, bind_id, field)) = parse_bindgroup_key(&key) {
            let entry = upsert_bind_entry(&mut d.bind_groups, scope, bind_id);
            match field {
                "name" => {
                    let parts: Vec<&str> = val.split(',').map(|s| s.trim()).collect();
                    if parts.len() >= 2 {
                        if !parts[0].is_empty() {
                            entry.category = parts[0].to_string();
                        }
                        if !parts[1].is_empty() {
                            entry.name = parts[1].to_string();
                        }
                        if let Some(opt) = parts.get(2) {
                            if matches!(*opt, "1" | "true") {
                                entry.default_on = true;
                            } else if matches!(*opt, "0" | "false") {
                                entry.default_on = false;
                            }
                        }
                    } else if !val.is_empty() {
                        entry.name = val.to_string();
                    }
                }
                "default" => {
                    let low = val.to_ascii_lowercase();
                    entry.default_on = matches!(low.as_str(), "1" | "true" | "yes");
                }
                _ => {}
            }
            continue;
        }
        match key.as_str() {
            "name" if !val.is_empty() => d.name = val.to_string(),
            "ghost.name" if !val.is_empty() => d.ghost_name = val.to_string(),
            "sakura.name" | "char0.name" if !val.is_empty() => d.sakura_name = val.to_string(),
            "kero.name" | "char1.name" if !val.is_empty() => d.kero_name = val.to_string(),
            "sakura.balloon.offsetx" | "char0.balloon.offsetx" => {
                d.sakura_balloon_offsetx = int_safe(Some(val), d.sakura_balloon_offsetx);
            }
            "sakura.balloon.offsety" | "char0.balloon.offsety" => {
                d.sakura_balloon_offsety = int_safe(Some(val), d.sakura_balloon_offsety);
            }
            "kero.balloon.offsetx" | "char1.balloon.offsetx" => {
                d.kero_balloon_offsetx = int_safe(Some(val), d.kero_balloon_offsetx);
            }
            "kero.balloon.offsety" | "char1.balloon.offsety" => {
                d.kero_balloon_offsety = int_safe(Some(val), d.kero_balloon_offsety);
            }
            "sakura.balloon.alignment" | "char0.balloon.alignment" => {
                let low = val.to_ascii_lowercase();
                d.sakura_balloon_alignment = if low == "left" || low == "right" {
                    low
                } else {
                    "none".to_string()
                };
            }
            "kero.balloon.alignment" | "char1.balloon.alignment" => {
                let low = val.to_ascii_lowercase();
                d.kero_balloon_alignment = if low == "left" || low == "right" {
                    low
                } else {
                    "none".to_string()
                };
            }
            "display.scale" | "scale" => {
                if let Ok(sc) = val.parse::<f64>() {
                    if sc.is_finite() && (0.5..=4.0).contains(&sc) {
                        d.display_scale = sc;
                    }
                }
            }
            "seriko.use_self_alpha" => {
                let low = val.to_ascii_lowercase();
                if matches!(low.as_str(), "1" | "true" | "yes") {
                    d.use_self_alpha = Some(true);
                } else if matches!(low.as_str(), "0" | "false" | "no") {
                    d.use_self_alpha = Some(false);
                }
            }
            _ => {}
        }
    }
    d.bind_groups.sort_by_key(|b| (b.scope, b.bind_id));
    d
}

fn strip_surface_header_prefix(tok: &str) -> &str {
    let b = tok.as_bytes();
    if b.len() >= 14 && b[..14].eq_ignore_ascii_case(b"surface.append") {
        &tok[14..]
    } else if b.len() >= 7 && b[..7].eq_ignore_ascii_case(b"surface") {
        &tok[7..]
    } else {
        tok
    }
}

fn expand_surface_header(header: &str) -> (Vec<i32>, bool) {
    let clean = header.trim();
    let is_append = clean.len() >= 14
        && clean.as_bytes()[..14].eq_ignore_ascii_case(b"surface.append");
    let mut ids = BTreeSet::new();

    for part in clean.split(',') {
        let mut tok = part.trim();
        if tok.is_empty() {
            continue;
        }
        let excl = tok.starts_with('!');
        if excl {
            tok = tok[1..].trim();
        }
        let tok_c = strip_surface_header_prefix(tok).trim();
        if let Some((lhs, rhs)) = tok_c.split_once('-') {
            if let (Some(a), Some(b)) = (
                parse_ascii_digits_i32(lhs.trim()),
                parse_ascii_digits_i32(rhs.trim()),
            ) {
                let lo = a.min(b);
                let hi = a.max(b).min(8192);
                for x in lo..=hi {
                    if excl {
                        ids.remove(&x);
                    } else {
                        ids.insert(x);
                    }
                }
                continue;
            }
        }
        if let Ok(x) = tok_c.parse::<i32>() {
            if excl {
                ids.remove(&x);
            } else {
                ids.insert(x);
            }
        }
    }
    (ids.into_iter().collect(), is_append)
}

fn upsert_anim(sdef: &mut SurfaceDef, aid: i32) -> &mut SerikoAnimation {
    if let Some(idx) = sdef.animations.iter().position(|a| a.aid == aid) {
        return &mut sdef.animations[idx];
    }
    sdef.animations.push(SerikoAnimation {
        aid,
        interval: "never".to_string(),
        patterns: Vec::new(),
    });
    let idx = sdef.animations.len() - 1;
    &mut sdef.animations[idx]
}

fn upsert_pat(anim: &mut SerikoAnimation, pat: SerikoPattern) {
    if let Some(idx) = anim.patterns.iter().position(|p| p.index == pat.index) {
        anim.patterns[idx] = pat;
    } else {
        anim.patterns.push(pat);
    }
    anim.patterns.sort_by_key(|p| p.index);
}

/// Zero-regex signed integer extractor (matches `-?\d+`).
fn all_ints(s: &str) -> Vec<i32> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit()
            || (b[i] == b'-' && i + 1 < b.len() && b[i + 1].is_ascii_digit())
        {
            let start = i;
            if b[i] == b'-' {
                i += 1;
            }
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if let Ok(v) = s[start..i].parse::<i32>() {
                out.push(v);
            }
        } else {
            i += 1;
        }
    }
    out
}

/// Zero-regex parser for `^(\d+)patt[eu]rn(\d+)$`.
#[inline]
fn parse_s1_pattern_key(key: &str) -> Option<(i32, i32)> {
    let b = key.as_bytes();
    let mut i = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i == 0 || i + 7 >= b.len() {
        return None;
    }
    let mid = &b[i..i + 7];
    if mid != b"pattern" && mid != b"patturn" {
        return None;
    }
    let aid = key[..i].parse::<i32>().ok()?;
    let pidx = parse_ascii_digits_i32(&key[i + 7..])?;
    Some((aid, pidx))
}

fn apply_surface_line(sdef: &mut SurfaceDef, line: &str) {
    let parts: Vec<&str> = line.split(',').map(|p| p.trim()).collect();
    if parts.is_empty() {
        return;
    }
    let key = parts[0].to_ascii_lowercase();

    if let Some(cid) = key.strip_prefix("collision").and_then(parse_ascii_digits_i32) {
        if parts.len() >= 6 {
            let left = int_safe(Some(parts[1]), 0);
            let top = int_safe(Some(parts[2]), 0);
            let right = int_safe(Some(parts[3]), 0);
            let bottom = int_safe(Some(parts[4]), 0);
            if right > left && bottom > top {
                sdef.collisions.retain(|x| x.cid != cid);
                sdef.collisions.push(CollisionRect {
                    cid,
                    left,
                    top,
                    right,
                    bottom,
                    name: parts[5..].join(",").trim().to_string(),
                });
            }
        }
        return;
    }

    if let Some(eid) = key.strip_prefix("element").and_then(parse_ascii_digits_i32) {
        if parts.len() >= 3 {
            sdef.elements.retain(|x| x.eid != eid);
            sdef.elements.push(SurfaceElement {
                eid,
                method: parts[1].to_ascii_lowercase(),
                filename: parts[2].to_string(),
                x: int_safe(parts.get(3).copied(), 0),
                y: int_safe(parts.get(4).copied(), 0),
            });
        }
        return;
    }

    if let Some(aid) = key.strip_suffix("interval").and_then(parse_ascii_digits_i32) {
        if parts.len() >= 2 {
            upsert_anim(sdef, aid).interval = parts[1..].join(",").to_ascii_lowercase();
        }
        return;
    }

    if let Some((aid, pidx)) = parse_s1_pattern_key(&key) {
        if parts.len() >= 3 {
            let method = parts
                .get(3)
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_else(|| "overlay".to_string());
            let anim = upsert_anim(sdef, aid);
            if matches!(method.as_str(), "alternativestart" | "parallelstart" | "start") {
                let tail = if parts.len() > 4 {
                    parts[4..].join(",")
                } else {
                    parts[1].to_string()
                };
                upsert_pat(
                    anim,
                    SerikoPattern {
                        index: pidx,
                        method: "alternativestart".to_string(),
                        surface_id: -1,
                        delay_ms: 50,
                        offset_x: 0,
                        offset_y: 0,
                        alt_ids: all_ints(&tail),
                    },
                );
            } else {
                upsert_pat(
                    anim,
                    SerikoPattern {
                        index: pidx,
                        method,
                        surface_id: int_safe(Some(parts[1]), -1),
                        delay_ms: (int_safe(Some(parts[2]), 5).max(0) as u64) * 10,
                        offset_x: int_safe(parts.get(4).copied(), 0),
                        offset_y: int_safe(parts.get(5).copied(), 0),
                        alt_ids: Vec::new(),
                    },
                );
            }
        }
        return;
    }

    if let Some(rest) = key.strip_prefix("animation") {
        if let Some((aid_s, field)) = rest.split_once('.') {
            if let Some(aid) = parse_ascii_digits_i32(aid_s) {
                if field == "interval" {
                    if parts.len() >= 2 {
                        upsert_anim(sdef, aid).interval = parts[1..].join(",").to_ascii_lowercase();
                    }
                    return;
                }
                if let Some(pidx) = field.strip_prefix("pattern").and_then(parse_ascii_digits_i32) {
                    if parts.len() >= 3 {
                        let method = parts[1].to_ascii_lowercase();
                        let anim = upsert_anim(sdef, aid);
                        if matches!(method.as_str(), "alternativestart" | "parallelstart" | "start")
                        {
                            let tail = parts[2..].join(",");
                            upsert_pat(
                                anim,
                                SerikoPattern {
                                    index: pidx,
                                    method: "alternativestart".to_string(),
                                    surface_id: -1,
                                    delay_ms: 50,
                                    offset_x: 0,
                                    offset_y: 0,
                                    alt_ids: all_ints(&tail),
                                },
                            );
                        } else {
                            upsert_pat(
                                anim,
                                SerikoPattern {
                                    index: pidx,
                                    method,
                                    surface_id: int_safe(Some(parts[2]), -1),
                                    delay_ms: int_safe(parts.get(3).copied(), 50).max(0) as u64,
                                    offset_x: int_safe(parts.get(4).copied(), 0),
                                    offset_y: int_safe(parts.get(5).copied(), 0),
                                    alt_ids: Vec::new(),
                                },
                            );
                        }
                    }
                    return;
                }
            }
        }
    }

    if parts.len() >= 2 {
        match key.as_str() {
            "sakura.balloon.offsetx" | "char0.balloon.offsetx" => {
                sdef.sakura_balloon_offsetx = Some(int_safe(Some(parts[1]), 0));
            }
            "sakura.balloon.offsety" | "char0.balloon.offsety" => {
                sdef.sakura_balloon_offsety = Some(int_safe(Some(parts[1]), 0));
            }
            "kero.balloon.offsetx" | "char1.balloon.offsetx" => {
                sdef.kero_balloon_offsetx = Some(int_safe(Some(parts[1]), 0));
            }
            "kero.balloon.offsety" | "char1.balloon.offsety" => {
                sdef.kero_balloon_offsety = Some(int_safe(Some(parts[1]), 0));
            }
            _ => {}
        }
    }
}

pub fn parse_surfaces_txt(
    text: &str,
) -> (
    BTreeMap<i32, SurfaceDef>,
    HashMap<i32, Vec<i32>>,
    HashMap<i32, Vec<i32>>,
) {
    let mut surfaces: BTreeMap<i32, SurfaceDef> = BTreeMap::new();
    let mut sakura_aliases: HashMap<i32, Vec<i32>> = HashMap::new();
    let mut kero_aliases: HashMap<i32, Vec<i32>> = HashMap::new();

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Mode {
        Surface,
        SakuraAlias,
        KeroAlias,
        Skip,
    }

    let mut pending_header = String::new();
    let mut mode: Option<Mode> = None;
    let mut active_ids: Vec<i32> = Vec::new();

    for raw in text.lines() {
        let trimmed = raw.trim();
        let stripped = if trimmed.starts_with("//") { "" } else { trimmed };
        if stripped.is_empty() {
            continue;
        }

        if mode.is_none() {
            if let Some((before, after)) = stripped.split_once('{') {
                let hdr = if before.trim().is_empty() {
                    pending_header.as_str()
                } else {
                    before.trim()
                };
                let hl = hdr.to_ascii_lowercase();
                let next_mode = if hl.starts_with("surface") {
                    let (ids, is_append) = expand_surface_header(hdr);
                    active_ids = ids;
                    if !is_append {
                        for &sid in &active_ids {
                            surfaces.entry(sid).or_insert_with(|| SurfaceDef::new(sid));
                        }
                    }
                    Mode::Surface
                } else if hl == "sakura.surface.alias" {
                    Mode::SakuraAlias
                } else if hl == "kero.surface.alias" {
                    Mode::KeroAlias
                } else {
                    Mode::Skip
                };
                pending_header.clear();
                mode = Some(next_mode);

                let mut rem = after.trim();
                if !rem.is_empty() && rem != "}" {
                    if let Some((b, _)) = rem.split_once('}') {
                        rem = b.trim();
                    }
                    if next_mode == Mode::Surface && !rem.is_empty() {
                        for &sid in &active_ids {
                            let sdef = surfaces.entry(sid).or_insert_with(|| SurfaceDef::new(sid));
                            apply_surface_line(sdef, rem);
                        }
                    }
                }
                if after.contains('}') {
                    mode = None;
                }
            } else {
                pending_header = stripped.to_string();
            }
            continue;
        }

        if let Some((before, _)) = stripped.split_once('}') {
            let b = before.trim();
            if !b.is_empty() && mode == Some(Mode::Surface) {
                for &sid in &active_ids {
                    let sdef = surfaces.entry(sid).or_insert_with(|| SurfaceDef::new(sid));
                    apply_surface_line(sdef, b);
                }
            }
            mode = None;
            continue;
        }

        match mode {
            Some(Mode::Surface) => {
                for &sid in &active_ids {
                    let sdef = surfaces.entry(sid).or_insert_with(|| SurfaceDef::new(sid));
                    apply_surface_line(sdef, stripped);
                }
            }
            Some(Mode::SakuraAlias) | Some(Mode::KeroAlias) => {
                if let Some((k_str, v_str)) = stripped.split_once(',') {
                    if let Ok(src_id) = k_str.trim().parse::<i32>() {
                        let targets = all_ints(v_str);
                        if !targets.is_empty() {
                            if mode == Some(Mode::SakuraAlias) {
                                sakura_aliases.insert(src_id, targets);
                            } else {
                                kero_aliases.insert(src_id, targets);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    (surfaces, sakura_aliases, kero_aliases)
}

#[derive(Debug, Clone)]
pub struct ShellSummary {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct ShellManager {
    pub shell_roots: Vec<PathBuf>,
}

impl ShellManager {
    pub fn new(shell_roots: Vec<PathBuf>) -> Self {
        Self { shell_roots }
    }

    pub fn list_shells(&self) -> Vec<ShellSummary> {
        let mut found: BTreeMap<String, PathBuf> = BTreeMap::new();
        for root in self.shell_roots.iter().rev() {
            if !root.is_dir() {
                continue;
            }
            if let Ok(entries) = fs::read_dir(root) {
                let mut dirs: Vec<PathBuf> = entries
                    .filter_map(|e| e.ok().map(|x| x.path()))
                    .filter(|p| p.is_dir())
                    .collect();
                dirs.sort();
                for sub in dirs {
                    let has_desc = sub.join("descript.txt").is_file();
                    let has_surface = has_desc
                        || fs::read_dir(&sub).ok().is_some_and(|rd| {
                            rd.filter_map(|e| e.ok()).any(|e| {
                                let n = e.file_name().to_string_lossy().to_ascii_lowercase();
                                n.starts_with("surface") && n.ends_with(".png")
                            })
                        });
                    if has_surface {
                        if let Some(name) = sub.file_name().map(|s| s.to_string_lossy().to_string()) {
                            found.insert(name, sub);
                        }
                    }
                }
            }
        }

        let mut out: Vec<ShellSummary> = found
            .into_iter()
            .map(|(sid, sdir)| {
                let desc_path = sdir.join("descript.txt");
                let name = if desc_path.is_file() {
                    fs::read(&desc_path)
                        .map(|b| parse_descript_txt(&decode_ukagaka_bytes(&b)).name)
                        .unwrap_or_else(|_| sid.clone())
                } else {
                    sid.clone()
                };
                ShellSummary {
                    id: sid,
                    name,
                    path: sdir,
                }
            })
            .collect();

        out.sort_by_key(|item| {
            let idx = CURATED_SHELL_ORDER
                .iter()
                .position(|&x| x == item.id)
                .unwrap_or(CURATED_SHELL_ORDER.len());
            (idx, item.id.clone())
        });
        out
    }

    fn resolve_direct_shell_dir(&self, shell_id: &str) -> Option<(String, PathBuf)> {
        if shell_id.is_empty()
            || shell_id.contains('/')
            || shell_id.contains('\\')
            || shell_id.contains("..")
        {
            return None;
        }
        // Check roots in priority order (first root wins, matching `list_shells` reverse insertion).
        for root in &self.shell_roots {
            let cand = root.join(shell_id);
            if cand.is_dir() && cand.join("descript.txt").is_file() {
                return Some((shell_id.to_string(), cand));
            }
        }
        None
    }

    pub fn load_shell(&self, shell_id: &str) -> Result<ShellManifest, String> {
        let (chosen_id, sdir) = if let Some(direct) = self.resolve_direct_shell_dir(shell_id) {
            direct
        } else {
            let list = self.list_shells();
            if list.is_empty() {
                return Err(format!("No valid Ukagaka shells found in {:?}", self.shell_roots));
            }
            let chosen = list
                .iter()
                .find(|s| s.id == shell_id)
                .or_else(|| {
                    if shell_id == "akari_default" {
                        list.iter().find(|s| s.id == "neo_default")
                    } else {
                        None
                    }
                })
                .or_else(|| list.iter().find(|s| s.id == "neo_default"))
                .or_else(|| list.iter().find(|s| s.id == "akari_default"))
                .or_else(|| list.iter().find(|s| s.id == "master"))
                .unwrap_or(&list[0]);
            (chosen.id.clone(), chosen.path.clone())
        };

        let desc = fs::read(sdir.join("descript.txt"))
            .map(|b| parse_descript_txt(&decode_ukagaka_bytes(&b)))
            .unwrap_or_default();

        let (mut surfaces, mut sakura_aliases, mut kero_aliases) =
            if let Ok(b) = fs::read(sdir.join("surfaces.txt")) {
                parse_surfaces_txt(&decode_ukagaka_bytes(&b))
            } else {
                (BTreeMap::new(), HashMap::new(), HashMap::new())
            };

        if let Ok(b) = fs::read(sdir.join("alias.txt")) {
            let (_, extra_s, extra_k) = parse_surfaces_txt(&decode_ukagaka_bytes(&b));
            sakura_aliases.extend(extra_s);
            kero_aliases.extend(extra_k);
        }

        // Single-pass zero-Regex directory classification (replaces 4 passes + 3 regex captures per file).
        let mut legacy_txts: Vec<(i32, PathBuf)> = Vec::new();
        let mut pna_map: HashMap<i32, PathBuf> = HashMap::new();
        let mut png_entries: Vec<(i32, PathBuf)> = Vec::new();
        let mut has_pna_files = false;

        if let Ok(rd) = fs::read_dir(&sdir) {
            for ent in rd.filter_map(|e| e.ok()) {
                let fname_os = ent.file_name();
                let Some(fname) = fname_os.to_str() else {
                    continue;
                };
                let b = fname.as_bytes();
                let len = b.len();
                if len >= 4 && b[len - 4..].eq_ignore_ascii_case(b".pna") {
                    has_pna_files = true;
                    if len > 11 && b[..7].eq_ignore_ascii_case(b"surface") {
                        if let Ok(sid) = fname[7..len - 4].parse::<i32>() {
                            pna_map.insert(sid, ent.path());
                        }
                    }
                    continue;
                }
                if len > 11
                    && b[..7].eq_ignore_ascii_case(b"surface")
                    && b[len - 4..].eq_ignore_ascii_case(b".png")
                {
                    if let Ok(sid) = fname[7..len - 4].parse::<i32>() {
                        png_entries.push((sid, ent.path()));
                    }
                    continue;
                }
                if len > 12
                    && b[..7].eq_ignore_ascii_case(b"surface")
                    && b[len - 4..].eq_ignore_ascii_case(b".txt")
                    && matches!(b[len - 5], b's' | b'S' | b'a' | b'A')
                {
                    if let Ok(sid) = fname[7..len - 5].parse::<i32>() {
                        legacy_txts.push((sid, ent.path()));
                    }
                }
            }
        }

        if !legacy_txts.is_empty() {
            legacy_txts.sort_by(|a, b| a.1.cmp(&b.1));
            for (sid, p) in legacy_txts {
                if let Ok(b) = fs::read(&p) {
                    let sdef = surfaces.entry(sid).or_insert_with(|| SurfaceDef::new(sid));
                    for raw in decode_ukagaka_bytes(&b).lines() {
                        let trimmed = raw.trim();
                        if !trimmed.is_empty() && !trimmed.starts_with("//") {
                            apply_surface_line(sdef, trimmed);
                        }
                    }
                }
            }
        }

        for (sid, p) in png_entries {
            let sdef = surfaces.entry(sid).or_insert_with(|| SurfaceDef::new(sid));
            sdef.image_path = Some(p);
            if let Some(pna) = pna_map.get(&sid) {
                sdef.pna_path = Some(pna.clone());
            }
        }

        Ok(ShellManifest {
            shell_id: chosen_id,
            dir_path: sdir,
            descript: desc,
            surfaces,
            sakura_aliases,
            kero_aliases,
            size_cache: HashMap::new(),
            opaque_height_cache: HashMap::new(),
            overlay_ids_cache: None,
            has_pna_files,
        })
    }
}

#[derive(Debug, Clone)]
pub struct BalloonSurfaceMetrics {
    pub origin_x: i32,
    pub origin_y: i32,
    pub wordwrappoint_x: i32,
    pub validrect_bottom: i32,
}

impl Default for BalloonSurfaceMetrics {
    fn default() -> Self {
        Self {
            origin_x: 14,
            origin_y: 14,
            wordwrappoint_x: -16,
            validrect_bottom: -14,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BalloonSkin {
    pub balloon_id: String,
    pub name: String,
    pub dir_path: PathBuf,
    pub font_height: u32,
    pub font_rgb: (u8, u8, u8),
    pub anchor_rgb: (u8, u8, u8),
    pub cursor_rgb: (u8, u8, u8),
    pub sstp_msg_rgb: (u8, u8, u8),
    pub sstp_marker_x: i32,
    pub sstp_marker_y: i32,
    pub sstp_msg_x: i32,
    pub sstp_msg_y: i32,
    pub comm_x: i32,
    pub comm_y: i32,
    pub comm_w: i32,
    pub comm_h: i32,
    pub display_scale: f64,
    pub base_metrics: BalloonSurfaceMetrics,
    pub per_image_metrics: HashMap<String, BalloonSurfaceMetrics>,
}

impl BalloonSkin {
    pub fn load_frame_rgba(&self, scope: Scope, side: &str, large: bool) -> (RgbaBitmap, BalloonSurfaceMetrics) {
        let prefix = if scope == Scope::Kero { "balloonk" } else { "balloons" };
        let idx = (if large { 2 } else { 0 }) + (if side == "right" { 1 } else { 0 });
        let mut stem = format!("{prefix}{idx}");
        let mut cand = self.dir_path.join(format!("{stem}.png"));
        if !cand.is_file() {
            stem = format!("{prefix}{}", if side == "right" { 1 } else { 0 });
            cand = self.dir_path.join(format!("{stem}.png"));
        }
        let pna = cand.with_extension("pna");
        let rgba = load_ukagaka_rgba(&cand, if pna.is_file() { Some(&pna) } else { None })
            .unwrap_or_else(|| RgbaBitmap::from_solid(300, 150, 248, 248, 252, 240));
        let metrics = self
            .per_image_metrics
            .get(&stem)
            .cloned()
            .unwrap_or_else(|| self.base_metrics.clone());
        (rgba, metrics)
    }

    pub fn load_communicate_rgba(&self) -> Option<RgbaBitmap> {
        let cand = self.dir_path.join("balloonc0.png");
        if cand.is_file() {
            let pna = cand.with_extension("pna");
            return load_ukagaka_rgba(&cand, if pna.is_file() { Some(&pna) } else { None });
        }
        None
    }
}

#[derive(Debug, Clone)]
pub struct BalloonSummary {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct BalloonManager {
    pub balloon_roots: Vec<PathBuf>,
}

impl BalloonManager {
    pub fn new(balloon_roots: Vec<PathBuf>) -> Self {
        Self { balloon_roots }
    }

    pub fn list_balloons(&self) -> Vec<BalloonSummary> {
        let mut found: BTreeMap<String, PathBuf> = BTreeMap::new();
        for root in self.balloon_roots.iter().rev() {
            if !root.is_dir() {
                continue;
            }
            if let Ok(entries) = fs::read_dir(root) {
                let mut dirs: Vec<PathBuf> = entries
                    .filter_map(|e| e.ok().map(|x| x.path()))
                    .filter(|p| p.is_dir() && p.join("balloons0.png").is_file())
                    .collect();
                dirs.sort();
                for sub in dirs {
                    if let Some(name) = sub.file_name().map(|s| s.to_string_lossy().to_string()) {
                        found.insert(name, sub);
                    }
                }
            }
        }

        let mut out: Vec<BalloonSummary> = found
            .into_iter()
            .map(|(bid, bdir)| {
                let mut name = bid.clone();
                if let Ok(b) = fs::read(bdir.join("descript.txt")) {
                    for ln in decode_ukagaka_bytes(&b).lines() {
                        if let Some((k, v)) = ln.split_once(',') {
                            if k.trim().eq_ignore_ascii_case("name") && !v.trim().is_empty() {
                                name = v.trim().to_string();
                                break;
                            }
                        }
                    }
                }
                BalloonSummary {
                    id: bid,
                    name,
                    path: bdir,
                }
            })
            .collect();

        out.sort_by_key(|item| {
            let idx = CURATED_BALLOON_ORDER
                .iter()
                .position(|&x| x == item.id)
                .unwrap_or(CURATED_BALLOON_ORDER.len());
            (idx, item.id.clone())
        });
        out
    }

    fn resolve_direct_balloon_dir(&self, balloon_id: &str) -> Option<(String, PathBuf)> {
        if balloon_id.is_empty()
            || balloon_id.contains('/')
            || balloon_id.contains('\\')
            || balloon_id.contains("..")
        {
            return None;
        }
        for root in &self.balloon_roots {
            let cand = root.join(balloon_id);
            if cand.is_dir() && cand.join("descript.txt").is_file() {
                return Some((balloon_id.to_string(), cand));
            }
        }
        None
    }

    pub fn load_balloon(&self, balloon_id: &str) -> Result<BalloonSkin, String> {
        let (chosen_id, bdir) = if let Some(direct) = self.resolve_direct_balloon_dir(balloon_id) {
            direct
        } else {
            let list = self.list_balloons();
            if list.is_empty() {
                return Err(format!("No valid balloons found in {:?}", self.balloon_roots));
            }
            let chosen = list
                .iter()
                .find(|b| b.id == balloon_id)
                .or_else(|| list.iter().find(|b| b.id == "clean_default"))
                .or_else(|| list.iter().find(|b| b.id == "twin tail"))
                .unwrap_or(&list[0]);
            (chosen.id.clone(), chosen.path.clone())
        };

        let mut skin = BalloonSkin {
            balloon_id: chosen_id.clone(),
            name: chosen_id,
            dir_path: bdir.clone(),
            font_height: 12,
            font_rgb: (212, 213, 216),
            anchor_rgb: (0, 192, 0),
            cursor_rgb: (194, 197, 192),
            sstp_msg_rgb: (166, 166, 170),
            sstp_marker_x: 16,
            sstp_marker_y: -24,
            sstp_msg_x: 28,
            sstp_msg_y: -25,
            comm_x: 13,
            comm_y: 14,
            comm_w: 320,
            comm_h: 20,
            display_scale: 1.0,
            base_metrics: BalloonSurfaceMetrics::default(),
            per_image_metrics: HashMap::new(),
        };

        let (mut fr, mut fg, mut fb) = skin.font_rgb;
        let (mut ar, mut ag, mut ab) = skin.anchor_rgb;
        let (mut cr, mut cg, mut cb) = skin.cursor_rgb;
        let (mut sr, mut sg, mut sb) = skin.sstp_msg_rgb;

        if let Ok(b) = fs::read(bdir.join("descript.txt")) {
            for raw in decode_ukagaka_bytes(&b).lines() {
                let ln = raw.trim();
                if ln.is_empty() || ln.starts_with("//") {
                    continue;
                }
                let Some((k, v)) = ln.split_once(',') else {
                    continue;
                };
                let kl = k.trim().to_ascii_lowercase();
                let val = v.trim();
                match kl.as_str() {
                    "name" if !val.is_empty() => skin.name = val.to_string(),
                    "origin.x" => skin.base_metrics.origin_x = int_safe(Some(val), 14),
                    "origin.y" => skin.base_metrics.origin_y = int_safe(Some(val), 14),
                    "wordwrappoint.x" => skin.base_metrics.wordwrappoint_x = int_safe(Some(val), -16),
                    "validrect.bottom" => skin.base_metrics.validrect_bottom = int_safe(Some(val), -14),
                    "font.height" => skin.font_height = int_safe(Some(val), 12).max(10) as u32,
                    "font.color.r" => fr = int_safe(Some(val), fr as i32).clamp(0, 255) as u8,
                    "font.color.g" => fg = int_safe(Some(val), fg as i32).clamp(0, 255) as u8,
                    "font.color.b" => fb = int_safe(Some(val), fb as i32).clamp(0, 255) as u8,
                    "anchor.font.color.r" => ar = int_safe(Some(val), ar as i32).clamp(0, 255) as u8,
                    "anchor.font.color.g" => ag = int_safe(Some(val), ag as i32).clamp(0, 255) as u8,
                    "anchor.font.color.b" => ab = int_safe(Some(val), ab as i32).clamp(0, 255) as u8,
                    "cursor.font.color.r" => cr = int_safe(Some(val), cr as i32).clamp(0, 255) as u8,
                    "cursor.font.color.g" => cg = int_safe(Some(val), cg as i32).clamp(0, 255) as u8,
                    "cursor.font.color.b" => cb = int_safe(Some(val), cb as i32).clamp(0, 255) as u8,
                    "sstpmessage.font.color.r" => sr = int_safe(Some(val), sr as i32).clamp(0, 255) as u8,
                    "sstpmessage.font.color.g" => sg = int_safe(Some(val), sg as i32).clamp(0, 255) as u8,
                    "sstpmessage.font.color.b" => sb = int_safe(Some(val), sb as i32).clamp(0, 255) as u8,
                    "sstpmarker.x" => skin.sstp_marker_x = int_safe(Some(val), skin.sstp_marker_x),
                    "sstpmarker.y" => skin.sstp_marker_y = int_safe(Some(val), skin.sstp_marker_y),
                    "sstpmessage.x" => skin.sstp_msg_x = int_safe(Some(val), skin.sstp_msg_x),
                    "sstpmessage.y" => skin.sstp_msg_y = int_safe(Some(val), skin.sstp_msg_y),
                    "communicatebox.x" => skin.comm_x = int_safe(Some(val), skin.comm_x),
                    "communicatebox.y" => skin.comm_y = int_safe(Some(val), skin.comm_y),
                    "communicatebox.width" => skin.comm_w = int_safe(Some(val), skin.comm_w),
                    "communicatebox.height" => skin.comm_h = int_safe(Some(val), skin.comm_h),
                    "display.scale" | "scale" => {
                        if let Ok(sc) = val.parse::<f64>() {
                            if sc.is_finite() && (0.5..=4.0).contains(&sc) {
                                skin.display_scale = sc;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        skin.font_rgb = (fr, fg, fb);
        skin.anchor_rgb = (ar, ag, ab);
        skin.cursor_rgb = (cr, cg, cb);
        skin.sstp_msg_rgb = (sr, sg, sb);

        if let Ok(entries) = fs::read_dir(&bdir) {
            for ent in entries.filter_map(|e| e.ok()) {
                let p = ent.path();
                let fname = ent.file_name().to_string_lossy().to_ascii_lowercase();
                if fname.starts_with("balloon") && fname.ends_with("s.txt") {
                    if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                        let target_stem = stem.strip_suffix('s').unwrap_or(stem).to_string();
                        let mut m = skin.base_metrics.clone();
                        if let Ok(b) = fs::read(&p) {
                            for raw in decode_ukagaka_bytes(&b).lines() {
                                let ln = raw.trim();
                                if let Some((k, v)) = ln.split_once(',') {
                                    let val = v.trim();
                                    match k.trim().to_ascii_lowercase().as_str() {
                                        "origin.x" => m.origin_x = int_safe(Some(val), m.origin_x),
                                        "origin.y" => m.origin_y = int_safe(Some(val), m.origin_y),
                                        "wordwrappoint.x" => m.wordwrappoint_x = int_safe(Some(val), m.wordwrappoint_x),
                                        "validrect.bottom" => m.validrect_bottom = int_safe(Some(val), m.validrect_bottom),
                                        _ => {}
                                    }
                                }
                            }
                        }
                        skin.per_image_metrics.insert(target_stem, m);
                    }
                }
            }
        }

        Ok(skin)
    }
}

fn parse_kv_txt(text: &str) -> HashMap<String, String> {
    let mut kv = HashMap::new();
    for raw in text.lines() {
        let ln = raw.trim();
        if ln.is_empty() || ln.starts_with("//") || ln.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = ln.split_once(',') {
            kv.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    kv
}

fn safe_folder_id(raw_name: &str, fallback: &str) -> String {
    let cleaned: String = raw_name
        .trim()
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(|c| c == '.' || c == ' ');
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

fn is_safe_rel_path(rel: &str) -> bool {
    let p = Path::new(rel);
    !rel.is_empty()
        && !rel.starts_with('/')
        && p.components().all(|c| match c {
            Component::Normal(s) => !s.to_string_lossy().starts_with('.'),
            _ => false,
        })
}

#[derive(Debug, Clone)]
pub struct InstallNarResult {
    pub shells: Vec<String>,
    pub balloons: Vec<String>,
}

pub fn install_nar_archive(
    archive_path: &Path,
    shells_dest: &Path,
    balloons_dest: &Path,
) -> Result<InstallNarResult, String> {
    let file = fs::File::open(archive_path).map_err(|e| format!("Failed to open archive: {e}"))?;
    let mut zf = ZipArchive::new(file).map_err(|e| format!("Invalid ZIP/NAR archive: {e}"))?;

    let mut entries: Vec<(usize, String)> = Vec::new();
    let mut install_kv: HashMap<String, String> = HashMap::new();
    let mut ghost_kv: HashMap<String, String> = HashMap::new();

    for i in 0..zf.len() {
        let mut entry = zf.by_index(i).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let norm = entry
            .name()
            .replace('\\', "/")
            .trim_start_matches("./")
            .to_string();
        if !is_safe_rel_path(&norm) {
            continue;
        }
        let nl = norm.to_ascii_lowercase();
        if nl == "install.txt" {
            let mut buf = Vec::new();
            let _ = entry.read_to_end(&mut buf);
            install_kv = parse_kv_txt(&decode_ukagaka_bytes(&buf));
        } else if nl == "ghost/master/descript.txt" {
            let mut buf = Vec::new();
            let _ = entry.read_to_end(&mut buf);
            ghost_kv = parse_kv_txt(&decode_ukagaka_bytes(&buf));
        }
        entries.push((i, norm));
    }

    let is_surface_png = |fname: &str| -> bool {
        let b = fname.as_bytes();
        b.len() > 11
            && b[..7].eq_ignore_ascii_case(b"surface")
            && b[b.len() - 4..].eq_ignore_ascii_case(b".png")
            && b[7..b.len() - 4].iter().all(|c| c.is_ascii_digit())
    };

    let mut shell_dirs = BTreeSet::new();
    let mut balloon_dirs = BTreeSet::new();
    for (_, norm) in &entries {
        let (parent, fname) = match norm.rsplit_once('/') {
            Some((p, f)) => (p, f),
            None => ("", norm.as_str()),
        };
        if is_surface_png(fname) {
            shell_dirs.insert(parent.to_string());
        } else if fname.eq_ignore_ascii_case("balloons0.png") {
            balloon_dirs.insert(parent.to_string());
        }
    }

    let arch_stem = archive_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("custom_skin");

    let mut installed_shells = Vec::new();
    let mut installed_balloons = Vec::new();

    let extract_subtree = |zf: &mut ZipArchive<fs::File>,
                           prefix: &str,
                           dest_dir: &Path|
     -> Result<(), String> {
        let pfx = if prefix.is_empty() {
            String::new()
        } else {
            format!("{prefix}/")
        };
        let parent = dest_dir.parent().ok_or("Invalid dest dir")?;
        let tmp_dir = parent.join(format!(
            ".tmp_import_{}",
            dest_dir.file_name().unwrap_or_default().to_string_lossy()
        ));
        if tmp_dir.exists() {
            let _ = fs::remove_dir_all(&tmp_dir);
        }
        fs::create_dir_all(&tmp_dir).map_err(|e| e.to_string())?;

        for &(idx, ref norm) in &entries {
            if !pfx.is_empty() && !norm.starts_with(&pfx) {
                continue;
            }
            let rel = if pfx.is_empty() {
                norm.as_str()
            } else {
                &norm[pfx.len()..]
            };
            if !is_safe_rel_path(rel) {
                continue;
            }
            let fname = Path::new(rel)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            if fname.eq_ignore_ascii_case("install.txt") || fname.eq_ignore_ascii_case("delete.txt") {
                continue;
            }
            let target = tmp_dir.join(rel);
            if let Some(tp) = target.parent() {
                fs::create_dir_all(tp).map_err(|e| e.to_string())?;
            }
            let mut zentry = zf.by_index(idx).map_err(|e| e.to_string())?;
            let mut buf = Vec::new();
            zentry.read_to_end(&mut buf).map_err(|e| e.to_string())?;
            fs::write(&target, &buf).map_err(|e| e.to_string())?;
        }

        if dest_dir.exists() {
            let _ = fs::remove_dir_all(dest_dir);
        }
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        fs::rename(&tmp_dir, dest_dir).map_err(|e| e.to_string())?;
        Ok(())
    };

    for spfx in shell_dirs {
        let parts: Vec<&str> = spfx.split('/').filter(|p| !p.is_empty()).collect();
        let sid = if parts.is_empty() || spfx.eq_ignore_ascii_case("shell/master") {
            safe_folder_id(
                install_kv.get("directory").map(String::as_str).unwrap_or(arch_stem),
                arch_stem,
            )
        } else {
            safe_folder_id(parts.last().copied().unwrap_or(arch_stem), arch_stem)
        };
        let dst_dir = shells_dest.join(&sid);
        extract_subtree(&mut zf, &spfx, &dst_dir)?;

        let desc_file = dst_dir.join("descript.txt");
        if !ghost_kv.is_empty() && desc_file.is_file() {
            if let Ok(b) = fs::read(&desc_file) {
                let raw_desc = decode_ukagaka_bytes(&b);
                let d_kv = parse_kv_txt(&raw_desc);
                let mut additions = Vec::new();
                if !d_kv.contains_key("ghost.name") {
                    if let Some(v) = ghost_kv.get("name") {
                        additions.push(format!("ghost.name,{v}"));
                    }
                }
                if !d_kv.contains_key("sakura.name") {
                    if let Some(v) = ghost_kv.get("sakura.name") {
                        additions.push(format!("sakura.name,{v}"));
                    }
                }
                if !d_kv.contains_key("kero.name") {
                    if let Some(v) = ghost_kv.get("kero.name") {
                        additions.push(format!("kero.name,{v}"));
                    }
                }
                if !additions.is_empty() {
                    let mut lines: Vec<String> = vec!["charset,UTF-8".to_string()];
                    lines.extend(
                        raw_desc
                            .lines()
                            .filter(|ln| !ln.trim().to_ascii_lowercase().starts_with("charset,"))
                            .map(|s| s.to_string()),
                    );
                    lines.extend(additions);
                    let _ = fs::write(&desc_file, lines.join("\n") + "\n");
                }
            }
        }
        installed_shells.push(sid);
    }

    for bpfx in balloon_dirs {
        let parts: Vec<&str> = bpfx.split('/').filter(|p| !p.is_empty()).collect();
        let fallback_bid = format!("{arch_stem}_balloon");
        let bid = if parts.is_empty()
            || bpfx.eq_ignore_ascii_case("balloon")
            || bpfx.eq_ignore_ascii_case("balloon/master")
        {
            safe_folder_id(
                install_kv
                    .get("balloon.directory")
                    .map(String::as_str)
                    .unwrap_or(&fallback_bid),
                &fallback_bid,
            )
        } else {
            safe_folder_id(parts.last().copied().unwrap_or(&fallback_bid), &fallback_bid)
        };
        let dst_dir = balloons_dest.join(&bid);
        extract_subtree(&mut zf, &bpfx, &dst_dir)?;
        installed_balloons.push(bid);
    }

    Ok(InstallNarResult {
        shells: installed_shells,
        balloons: installed_balloons,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn bundled_cc0_assets_load_and_isolate_scopes() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets");
        let mgr = ShellManager::new(vec![root.join("shells")]);
        let mut manifest = mgr.load_shell("neo_default").expect("load neo_default");
        assert!((manifest.descript.display_scale - 2.0).abs() < 0.01);
        let s0 = manifest.compose_base_rgba(0).expect("surface 0");
        let s10 = manifest.compose_base_rgba(10).expect("surface 10");
        assert_eq!((s0.width, s0.height), (660, 1350));
        assert_eq!((s10.width, s10.height), (380, 420));
        assert!(s0.count_opaque_pixels() > 150_000);
        assert!(s10.count_opaque_pixels() > 8000);

        // Uncut-feet guard: bottom 2 transparent padding rows must be empty
        for bmp in [&s0, &s10] {
            let bottom_opaque: usize = (bmp.height.saturating_sub(2)..bmp.height)
                .map(|y| (0..bmp.width).filter(|&x| bmp.is_opaque_at(x as i32, y as i32)).count())
                .sum();
            assert_eq!(bottom_opaque, 0, "bottom transparent padding must remain free of cropped soles");
        }

        // Unyu periwinkle body color guard: vivid blue channel dominant over red (never bleached white)
        let mut blue_cnt: u64 = 0;
        let mut sum_r: u64 = 0;
        let mut sum_b: u64 = 0;
        for px in s10.data.chunks_exact(4) {
            if px[3] > 220 && (px[2] as i32) > (px[0] as i32) + 40 {
                blue_cnt += 1;
                sum_r += px[0] as u64;
                sum_b += px[2] as u64;
            }
        }
        assert!(blue_cnt > 15_000, "unyu interior periwinkle pixels too few: {blue_cnt}");
        let mean_r = (sum_r as f64) / (blue_cnt as f64);
        let mean_b = (sum_b as f64) / (blue_cnt as f64);
        assert!(mean_b >= 225.0, "unyu blue channel faded: mean_b={mean_b:.1}");
        assert!(mean_b - mean_r >= 70.0, "unyu washed out toward white: mean_r={mean_r:.1}, mean_b={mean_b:.1}");
        assert!(mean_r <= 175.0, "unyu red channel too bright/white: mean_r={mean_r:.1}");

        // Blink & lip-sync overlays 100..=113 exist, stay halo-free, and stay excluded from pose lists
        for ov_id in [100, 101, 102, 103, 104, 110, 111, 112, 113] {
            let ov = manifest
                .compose_base_rgba(ov_id)
                .unwrap_or_else(|| panic!("surface {ov_id} missing"));
            assert!(ov.count_opaque_pixels() > 30, "surface {ov_id} overlay empty");
        }
        // Straight-RGBA feathering guard: semi-transparent Unyu overlay edges must never blacken
        for ov_id in [111, 112] {
            let ov = manifest.compose_base_rgba(ov_id).expect("unyu overlay");
            let (mut f_cnt, mut f_b) = (0u64, 0u64);
            for px in ov.data.chunks_exact(4) {
                if (80..=180).contains(&px[3]) {
                    f_cnt += 1;
                    f_b += px[2] as u64;
                }
            }
            assert!(f_cnt > 20, "surface {ov_id} feathered edge pixels missing: {f_cnt}");
            let mean_f_b = (f_b as f64) / (f_cnt as f64);
            assert!(mean_f_b >= 190.0, "surface {ov_id} feathered edges darkened (black halo): {mean_f_b:.1}");
        }

        // Strict scope isolation check: kero must NEVER resolve to 0..=9 or blink/talk overlays
        let k_ids = manifest.valid_surface_ids(Scope::Kero, 40);
        assert!(k_ids.contains(&10));
        assert!(k_ids.iter().all(|&id| id >= 10 && id < 100));
        let s_ids = manifest.valid_surface_ids(Scope::Sakura, 120);
        let k_ids_wide = manifest.valid_surface_ids(Scope::Kero, 120);
        for ov_id in 100..=113 {
            assert!(!s_ids.contains(&ov_id), "overlay {ov_id} leaked into Sakura poses: {s_ids:?}");
            assert!(!k_ids_wide.contains(&ov_id), "overlay {ov_id} leaked into Kero poses: {k_ids_wide:?}");
        }
        assert_eq!(manifest.resolve_surface_id(Scope::Kero, 0), 10);
        assert_eq!(manifest.resolve_surface_id(Scope::Kero, 5), 12);
        assert_eq!(manifest.resolve_surface_id(Scope::Kero, 1), 11);
        assert_eq!(manifest.resolve_surface_id(Scope::Sakura, 10), 0);

        let bmgr = BalloonManager::new(vec![root.join("balloons")]);
        let bskin = bmgr.load_balloon("clean_default").expect("load clean_default");
        assert!((bskin.display_scale - 2.0).abs() < 0.01);
        let (frame, _metrics) = bskin.load_frame_rgba(Scope::Sakura, "left", false);
        assert!(frame.count_opaque_pixels() > 40000);
    }

    #[test]
    fn wobble_tolerant_stroke_detector_triggers_cleanly() {
        let mut det = StrokeDetector::new();
        let head = CollisionRect {
            cid: 0,
            left: 50,
            top: 20,
            right: 170,
            bottom: 100,
            name: "Head".to_string(),
        };
        let t0 = Instant::now();
        assert_eq!(det.update_at((80.0, 60.0), Some(&head), t0), None);
        // Simulate 1-frame dip outside Head within 0.65s wobble grace window
        assert_eq!(
            det.update_at((120.0, 65.0), None, t0 + Duration::from_millis(50)),
            None
        );
        assert_eq!(
            det.update_at((150.0, 60.0), Some(&head), t0 + Duration::from_millis(100)),
            None
        );
        assert_eq!(
            det.update_at((70.0, 62.0), Some(&head), t0 + Duration::from_millis(150)),
            None
        );
        let triggered = det.update_at((155.0, 58.0), Some(&head), t0 + Duration::from_millis(200));
        assert_eq!(triggered.as_deref(), Some("Head"));
    }

    #[test]
    fn local_classic_shells_isolate_unyu_if_installed() {
        let mut search_shells = vec![crate::config_store::default_user_data_dir().join("shells")];
        for legacy in crate::config_store::legacy_user_data_dirs() {
            search_shells.push(legacy.join("shells"));
        }
        search_shells.retain(|d| d.join("master").is_dir());
        if search_shells.is_empty() {
            return;
        }
        let mgr = ShellManager::new(search_shells);
        let mut master = mgr.load_shell("master").expect("load master");
        assert!(master.is_full_pose_for_scope(Scope::Sakura, 0, false));
        assert!(!master.is_full_pose_for_scope(Scope::Kero, 0, false));
        assert_eq!(master.resolve_surface_id(Scope::Kero, 0), 10);
        let u_bmp = master.compose_base_rgba(10).expect("unyu surface10");
        assert!(u_bmp.count_opaque_pixels() > 1500);
        // Top of Unyu head (around (72, 165) in master surface10) should hit synthesized Head
        let (bx0, by0, bx1, _) = u_bmp.opaque_bbox().expect("bbox");
        let mid_x = (bx0 + bx1) / 2;
        let top_y = (by0..by0 + 60)
            .find(|&y| u_bmp.is_opaque_at(mid_x, y) || u_bmp.is_opaque_at(bx0 + 30, y))
            .unwrap_or(by0 + 10);
        let probe_x = if u_bmp.is_opaque_at(mid_x, top_y) { mid_x } else { bx0 + 30 };
        let hit = master.hit_collision(10, Scope::Kero, &u_bmp, probe_x, top_y);
        assert_eq!(hit.map(|c| c.name).as_deref(), Some("Head"));
    }

    #[test]
    fn neo_default_seriko_animations_cover_talk_and_safe_blinks() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets");
        let mgr = ShellManager::new(vec![root.join("shells")]);
        let manifest = mgr.load_shell("neo_default").expect("load neo_default");
        for sid in (0..=8).chain(10..=12) {
            let sdef = manifest
                .surfaces
                .get(&sid)
                .unwrap_or_else(|| panic!("surface {sid} missing"));
            let has_talk = sdef.animations.iter().any(|a| a.interval.starts_with("talk"));
            assert!(has_talk, "surface {sid} missing SERIKO talk lip-sync");
            let has_blink = sdef
                .animations
                .iter()
                .any(|a| a.interval.starts_with("sometimes"));
            let expect_blink = matches!(sid, 0 | 1 | 3 | 4 | 5 | 7 | 10);
            assert_eq!(
                has_blink, expect_blink,
                "surface {sid} blink presence mismatch (expected {expect_blink})"
            );
        }
    }

    #[test]
    fn sdf_primitives_and_three_slice_resize_render_cleanly() {
        let mut bmp = RgbaBitmap::new_transparent(120, 80);
        bmp.draw_aa_rounded_box(
            (8.0, 8.0, 102.0, 72.0),
            12.0,
            [248, 251, 255, 245],
            [236, 244, 255, 245],
            2.0,
            [110, 148, 220, 235],
            [59, 130, 246, 235],
            6.0,
            2.0,
            [20, 40, 80, 90],
            120,
        );
        bmp.draw_aa_tail_pointer(
            (8.0, 8.0, 102.0, 72.0),
            true,
            34.0,
            12.0,
            7.0,
            [242, 247, 255, 245],
            2.0,
            [80, 140, 230, 235],
        );
        bmp.draw_aa_circle(24.0, 24.0, 6.0, [147, 197, 253, 255], [37, 99, 235, 255]);
        bmp.draw_aa_segment(84.0, 20.0, 92.0, 28.0, 2.0, [255, 255, 255, 255]);
        assert!(bmp.count_opaque_pixels() > 4500);
        // Pointer tip outside box x=102..112 should now contain opaque pixels
        assert!(bmp.is_opaque_at(107, 34), "tail pointer interior should be filled");

        let stretched = bmp.resized_three_slice_v(120, 160, 0.25);
        assert_eq!((stretched.width, stretched.height), (120, 160));
        assert!(stretched.count_opaque_pixels() > 8000);
    }

    #[test]
    fn pna_alpha_mask_and_classic_shells_preserve_black_outfits() {
        let tmp_dir = std::env::temp_dir().join(format!("nanikaai_pna_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp_dir);
        fs::create_dir_all(&tmp_dir).expect("create tmp dir");

        // 1) RGB PNG with (0,0,0) bg AND (0,0,0) black outfit + companion PNG-encoded .pna mask
        let png_path = tmp_dir.join("surface0.png");
        let pna_tmp = tmp_dir.join("surface0_mask_tmp.png");
        let pna_path = tmp_dir.join("surface0.pna");
        let mut rgb = image::RgbImage::new(16, 16);
        let mut mask = image::RgbImage::new(16, 16);
        for y in 4..12 {
            for x in 4..12 {
                // Opaque black pixels inside the dress ((0,0,0) RGB, mask=255)
                rgb.put_pixel(x, y, image::Rgb([0, 0, 0]));
                mask.put_pixel(x, y, image::Rgb([255, 255, 255]));
            }
        }
        rgb.save(&png_path).expect("save png");
        mask.save(&pna_tmp).expect("save mask");
        fs::rename(&pna_tmp, &pna_path).expect("rename .pna");

        let bmp = load_ukagaka_rgba(&png_path, None).expect("decode png+pna");
        assert!(!bmp.is_opaque_at(0, 0), "(0,0) corner must be transparent via .pna");
        assert!(bmp.is_opaque_at(8, 8), "black outfit interior matching bg RGB must stay opaque via .pna");
        assert_eq!(bmp.count_opaque_pixels(), 64);

        // 2) Native RGBA PNG where corner (0,0,0,0) and black lineart (0,0,0,255) share RGB=(0,0,0)
        let rgba_path = tmp_dir.join("native_rgba.png");
        let mut rgba = image::RgbaImage::new(12, 12);
        for y in 3..9 {
            for x in 3..9 {
                rgba.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
            }
        }
        rgba.save(&rgba_path).expect("save rgba");
        let rgba_bmp = load_ukagaka_rgba(&rgba_path, None).expect("decode rgba");
        assert!(!rgba_bmp.is_opaque_at(0, 0));
        assert!(rgba_bmp.is_opaque_at(6, 6), "native RGBA black lineart must stay opaque");
        let _ = fs::remove_dir_all(&tmp_dir);

        // 3) Curated ordering check: default skins must come first
        assert_eq!(CURATED_SHELL_ORDER.first().copied(), Some("neo_default"));
        assert_eq!(CURATED_BALLOON_ORDER.first().copied(), Some("clean_default"));

        // 4) Local classic shell & balloon verification when user shells are present
        let mut user_dirs = vec![crate::config_store::default_user_data_dir()];
        for legacy in crate::config_store::legacy_user_data_dirs() {
            if !user_dirs.contains(&legacy) {
                user_dirs.push(legacy);
            }
        }
        let mut shell_dirs: Vec<PathBuf> = user_dirs.iter().map(|d| d.join("shells")).collect();
        shell_dirs.retain(|d| d.join("mayura").is_dir());
        if !shell_dirs.is_empty() {
            let smgr = ShellManager::new(shell_dirs);
            let list = smgr.list_shells();
            for s in &list {
                let mut mf = smgr.load_shell(&s.id).unwrap_or_else(|e| panic!("load {}: {e}", s.id));
                let s0_id = mf.resolve_surface_id(Scope::Sakura, 0);
                let s10_id = mf.resolve_surface_id(Scope::Kero, 10);
                let s0 = mf.compose_base_rgba(s0_id).unwrap_or_else(|| panic!("{} surface0 ({s0_id}) missing", s.id));
                let s10 = mf.compose_base_rgba(s10_id).unwrap_or_else(|| panic!("{} surface10 ({s10_id}) missing", s.id));
                assert!(s0.count_opaque_pixels() > 3000, "{} s0 too sparse", s.id);
                assert!(s10.count_opaque_pixels() > 1000, "{} s10 too sparse", s.id);
            }
            let mayura = smgr.load_shell("mayura").expect("load mayura");
            let m0 = mayura.compose_base_rgba(0).expect("mayura s0");
            let m10 = mayura.compose_base_rgba(10).expect("mayura s10");
            assert!(!m0.is_opaque_at(0, 0), "mayura s0 corner must be transparent");
            assert!(!m10.is_opaque_at(0, 0), "mayura s10 corner must be transparent");
            // mayura s10 is black Unyu: center (74, 64) has RGB=(0,0,0) and must remain opaque via .pna
            assert!(m10.is_opaque_at(74, 64), "mayura s10 black body must not be color-keyed away");
            assert!(m10.count_opaque_pixels() > 6000, "mayura s10 opaque px={}", m10.count_opaque_pixels());
            assert!(m0.count_opaque_pixels() > 50_000, "mayura s0 opaque px={}", m0.count_opaque_pixels());
        }
        let mut balloon_dirs: Vec<PathBuf> = user_dirs.iter().map(|d| d.join("balloons")).collect();
        balloon_dirs.retain(|d| d.join("emily4").is_dir());
        if !balloon_dirs.is_empty() {
            let bmgr = BalloonManager::new(balloon_dirs);
            let emily = bmgr.load_balloon("emily4").expect("load emily4");
            let (fr, _) = emily.load_frame_rgba(Scope::Sakura, "left", false);
            assert!(!fr.is_opaque_at(0, 0), "emily4 corner must be transparent via .pna");
            assert!(fr.is_opaque_at((fr.width / 2) as i32, (fr.height / 2) as i32));
        }
    }
}
