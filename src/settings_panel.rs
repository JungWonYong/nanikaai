use crate::config_store::AgentConfig;
use crate::gui::TextRenderer;
use crate::i18n::{format_seconds, ui_strings, UiLang};
use crate::shell_parser::RgbaBitmap;

pub const SETTINGS_LOGICAL_W: u32 = 540;
pub const SETTINGS_LOGICAL_H: u32 = 476;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SliderKind {
    SkinOpacity,
    BalloonOpacity,
    CharacterScale,
    AutoTalkInterval,
    InterestWeight,
    VoiceSpeed,
    VoiceIntonation,
}

impl SliderKind {
    pub fn bounds(self) -> (f32, f32) {
        match self {
            SliderKind::SkinOpacity => (0.15, 1.00),
            SliderKind::BalloonOpacity => (0.25, 1.00),
            SliderKind::CharacterScale => (0.50, 1.50),
            SliderKind::AutoTalkInterval => (0.0, 600.0),
            SliderKind::InterestWeight => (0.0, 0.80),
            SliderKind::VoiceSpeed => (0.75, 1.35),
            SliderKind::VoiceIntonation => (0.70, 1.50),
        }
    }

    pub fn quantize_from_fraction(self, frac: f32) -> f32 {
        match self {
            SliderKind::AutoTalkInterval => {
                if frac <= 0.04 {
                    0.0
                } else {
                    (((30.0 + 570.0 * ((frac - 0.04) / 0.96).clamp(0.0, 1.0)) / 10.0).round()
                        * 10.0)
                        .clamp(30.0, 600.0)
                }
            }
            SliderKind::InterestWeight => {
                let raw = 0.80 * frac.clamp(0.0, 1.0);
                (raw * 20.0).round() / 20.0
            }
            _ => {
                let (min_v, max_v) = self.bounds();
                let raw = min_v + (max_v - min_v) * frac.clamp(0.0, 1.0);
                (raw * 100.0).round() / 100.0
            }
        }
    }

    pub fn fraction_of(self, value: f32) -> f32 {
        match self {
            SliderKind::AutoTalkInterval => {
                if value < 30.0 {
                    0.0
                } else {
                    (0.04 + 0.96 * ((value.clamp(30.0, 600.0) - 30.0) / 570.0)).clamp(0.04, 1.0)
                }
            }
            SliderKind::InterestWeight => (value / 0.80).clamp(0.0, 1.0),
            _ => {
                let (min_v, max_v) = self.bounds();
                ((value - min_v) / (max_v - min_v)).clamp(0.0, 1.0)
            }
        }
    }

    pub fn action(self, value: f32) -> SettingsAction {
        match self {
            SliderKind::SkinOpacity => SettingsAction::SetSkinOpacity(value),
            SliderKind::BalloonOpacity => SettingsAction::SetBalloonOpacity(value),
            SliderKind::CharacterScale => SettingsAction::SetCharacterScale(value),
            SliderKind::AutoTalkInterval => {
                SettingsAction::SetAutoTalkInterval(if value < 30.0 {
                    0
                } else {
                    (value.round() as u64).clamp(30, 1800)
                })
            }
            SliderKind::InterestWeight => SettingsAction::SetInterestWeight(value),
            SliderKind::VoiceSpeed => SettingsAction::SetVoiceSpeed(value),
            SliderKind::VoiceIntonation => SettingsAction::SetVoiceIntonation(value),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SettingsAction {
    Close,
    SelectTab(usize),
    SetSkinOpacity(f32),
    SetBalloonOpacity(f32),
    SetCharacterScale(f32),
    ToggleOpaqueOnHover,
    ToggleLive2dMotion,
    ToggleEyeTracking,
    ToggleKero,
    CycleShell(i32),
    CycleBalloon(i32),
    ToggleAlwaysOnTop,
    ToggleClickThrough,
    ToggleLockPosition,
    ToggleSnapToBottom,
    ToggleHourlyChime,
    CycleUiLanguage(i32),
    ToggleQuietMode,
    ToggleAutoHideFullscreen,
    ToggleHideCharacters,
    MoveNextMonitor,
    CyclePomodoroPreset(i32),
    TogglePomodoro,
    StopPomodoro,
    SkipPomodoro,
    ShowFocusReport,
    ShowBacklog,
    CopyLastReply,
    ToggleCalendarEnabled,
    ToggleCalendarOsNative,
    CycleCalendarBriefing(i32),
    CycleCalendarTravelMins(i32),
    PasteCalendarIcsUrl,
    SyncCalendarNow,
    ShowCalendarAgenda,
    ToggleAutoStart,
    CyclePowerSaveMode(i32),
    ToggleLowBatteryAlert,
    ToggleMacosAcceptFirstMouse,
    ToggleMacosShadow,
    ToggleMacosDock,
    ToggleWindowsSkipTaskbar,
    ToggleWindowsShadow,
    ToggleLinuxPreferX11,
    ToggleLinuxWorkarea,
    ToggleVoiceTts,
    CycleTtsEngine(i32),
    CycleSakuraVoice(i32),
    CycleKeroVoice(i32),
    CycleKeroArchetype(i32),
    CycleKindleTtsEngine(i32),
    CycleKindleVoice(i32),
    SetVoiceSpeed(f32),
    SetVoiceIntonation(f32),
    PreviewVoice(u8),
    InstallAivmModel(String, String),
    UninstallAivmModel(String, String),
    CycleProvider(i32),
    CycleRouterModel(i32),
    CycleCodingModel(i32),
    CycleReasoningModel(i32),
    CycleCloudFallback(i32),
    SetupLocalAi,
    OpenHwAdvisor,
    ToggleEnableTools,
    ToggleEnableClipboard,
    CycleAutoTalkInterval(i32),
    SetAutoTalkInterval(u64),
    SetInterestWeight(f32),
    ClearInterests,
    OpenConfigFolder,
    ClearHistory,
    ResetPositions,
    ResetTab(usize),
    ResetDefaults,
}

#[derive(Clone, Debug)]
pub struct SettingsPanelData {
    pub cfg: AgentConfig,
    pub config_path_display: String,
    pub active_shell_name: String,
    pub active_balloon_name: String,
    pub provider_label: String,
    pub tts_engine_label: String,
    pub sakura_voice_label: String,
    pub kero_voice_label: String,
    pub kero_archetype_label: String,
    pub kindle_tts_engine_label: String,
    pub kindle_voice_label: String,
    pub recommended_local_ai_hint: String,
    pub local_ai_setup_busy: bool,
    pub interests_summary: String,
    pub ui_lang: UiLang,
    pub ui_language_label: String,
    pub characters_hidden: bool,
    pub pomodoro_preset_label: String,
    pub pomodoro_button_label: String,
    pub focus_summary_label: String,
    pub power_save_label: String,
    pub installed_aivm_models: Vec<crate::companion_extras::InstalledAivmModel>,
    pub aivm_busy_label: Option<String>,
    pub calendar_status_summary: String,
    pub calendar_briefing_label: String,
    pub calendar_travel_label: String,
}

#[derive(Clone, Debug)]
pub enum SettingsHitKind {
    Action(SettingsAction),
    Slider {
        kind: SliderKind,
        track_x0: f64,
        track_x1: f64,
    },
}

#[derive(Clone, Debug)]
pub struct SettingsHitTarget {
    pub key: String,
    pub rect: (f64, f64, f64, f64),
    pub kind: SettingsHitKind,
}

#[derive(Debug)]
pub struct SettingsPanelModel {
    pub active_tab: usize,
    pub scroll_px: f32,
    pub max_scroll_px: f32,
    pub hovered_key: Option<String>,
    pub dragging_slider: Option<(SliderKind, f64, f64)>,
    pub hit_targets: Vec<SettingsHitTarget>,
    pub header_drag_rect: (f64, f64, f64, f64),
    pub vp_rect: (f64, f64, f64, f64),
    scratch_vp_bmp: RgbaBitmap,
    modified_keys: Vec<&'static str>,
}

impl Default for SettingsPanelModel {
    fn default() -> Self {
        Self::new()
    }
}

impl SettingsPanelModel {
    pub fn new() -> Self {
        Self {
            active_tab: 0,
            scroll_px: 0.0,
            max_scroll_px: 0.0,
            hovered_key: None,
            dragging_slider: None,
            hit_targets: Vec::with_capacity(48),
            header_drag_rect: (8.0, 6.0, 492.0, 48.0),
            vp_rect: (14.0, 92.0, 526.0, 422.0),
            scratch_vp_bmp: RgbaBitmap {
                width: 0,
                height: 0,
                data: Vec::new(),
            },
            modified_keys: Vec::with_capacity(48),
        }
    }

    pub fn release_scratch(&mut self) {
        self.scratch_vp_bmp = RgbaBitmap {
            width: 0,
            height: 0,
            data: Vec::new(),
        };
    }

    pub fn select_tab(&mut self, tab: usize) {
        self.active_tab = tab.min(3);
        self.scroll_px = 0.0;
        self.dragging_slider = None;
        self.hovered_key = None;
    }

    pub fn scroll_by(&mut self, dy: f32) -> bool {
        if self.max_scroll_px <= 0.5 {
            if self.scroll_px != 0.0 {
                self.scroll_px = 0.0;
                return true;
            }
            return false;
        }
        let next = (self.scroll_px - dy).clamp(0.0, self.max_scroll_px);
        let changed = (next - self.scroll_px).abs() > 0.25;
        self.scroll_px = next;
        changed
    }

    pub fn target_center(&self, key: &str) -> Option<(f64, f64)> {
        self.hit_targets
            .iter()
            .find(|t| t.key == key)
            .map(|t| ((t.rect.0 + t.rect.2) * 0.5, (t.rect.1 + t.rect.3) * 0.5))
    }

    pub fn slider_point(&self, kind: SliderKind, frac: f32) -> Option<(f64, f64)> {
        self.hit_targets.iter().find_map(|t| match t.kind {
            SettingsHitKind::Slider {
                kind: k,
                track_x0,
                track_x1,
            } if k == kind => {
                let f = frac.clamp(0.0, 1.0) as f64;
                let x = track_x0 + (track_x1 - track_x0) * f;
                let y = (t.rect.1 + t.rect.3) * 0.5;
                Some((x, y))
            }
            _ => None,
        })
    }

    pub fn handle_pointer_move(&mut self, local: (f64, f64)) -> (bool, Option<SettingsAction>) {
        if let Some((kind, x0, x1)) = self.dragging_slider {
            let span = (x1 - x0).max(1.0);
            let frac = ((local.0 - x0) / span) as f32;
            let val = kind.quantize_from_fraction(frac);
            return (true, Some(kind.action(val)));
        }
        let new_hover = self
            .hit_targets
            .iter()
            .rev()
            .find(|t| {
                local.0 >= t.rect.0
                    && local.0 <= t.rect.2
                    && local.1 >= t.rect.1
                    && local.1 <= t.rect.3
            })
            .map(|t| t.key.clone());
        let changed = self.hovered_key != new_hover;
        self.hovered_key = new_hover;
        (changed, None)
    }

    pub fn handle_mouse_press(
        &mut self,
        local: (f64, f64),
    ) -> (bool, bool, Option<SettingsAction>) {
        if let Some(hit) = self.hit_targets.iter().rev().find(|t| {
            local.0 >= t.rect.0 && local.0 <= t.rect.2 && local.1 >= t.rect.1 && local.1 <= t.rect.3
        }) {
            match &hit.kind {
                SettingsHitKind::Slider {
                    kind,
                    track_x0,
                    track_x1,
                } => {
                    let span = (track_x1 - track_x0).max(1.0);
                    let frac = ((local.0 - track_x0) / span) as f32;
                    let val = kind.quantize_from_fraction(frac);
                    self.dragging_slider = Some((*kind, *track_x0, *track_x1));
                    return (true, false, Some(kind.action(val)));
                }
                SettingsHitKind::Action(act) => {
                    return (true, false, Some(act.clone()));
                }
            }
        }
        let in_header = local.0 >= self.header_drag_rect.0
            && local.0 <= self.header_drag_rect.2
            && local.1 >= self.header_drag_rect.1
            && local.1 <= self.header_drag_rect.3;
        (false, in_header, None)
    }

    pub fn handle_mouse_release(&mut self) {
        self.dragging_slider = None;
    }

    pub fn render(
        &mut self,
        data: &SettingsPanelData,
        text_renderer: &mut TextRenderer,
        scale: f32,
    ) -> RgbaBitmap {
        let mut canvas = RgbaBitmap {
            width: 0,
            height: 0,
            data: Vec::new(),
        };
        self.render_into(&mut canvas, data, text_renderer, scale);
        canvas
    }

    pub fn render_into(
        &mut self,
        canvas: &mut RgbaBitmap,
        data: &SettingsPanelData,
        text_renderer: &mut TextRenderer,
        scale: f32,
    ) {
        let w_log = SETTINGS_LOGICAL_W as f32;
        let h_log = SETTINGS_LOGICAL_H as f32;
        let pw = (w_log * scale).round().max(1.0) as u32;
        let ph = (h_log * scale).round().max(1.0) as u32;
        canvas.reset_transparent(pw, ph);

        self.hit_targets.clear();

        // Outer glassmorphism frame
        let pad = 4.0 * scale;
        canvas.draw_aa_rounded_box(
            (pad, pad, pw as f32 - pad, ph as f32 - pad),
            14.0 * scale,
            [16, 24, 46, 246],
            [11, 17, 34, 249],
            1.4 * scale,
            [96, 154, 245, 195],
            [59, 130, 246, 195],
            4.0 * scale,
            1.5 * scale,
            [6, 10, 22, 95],
            70,
        );

        let s = ui_strings(data.ui_lang);

        // Header bar
        text_renderer.draw_inline_text(
            canvas,
            s.settings_title,
            (20.0 * scale).round() as i32,
            (18.5 * scale).round() as i32,
            (18.0 * scale).round() as i32,
            (484.0 * scale).round() as i32,
            14.0 * scale,
            18.0 * scale,
            (238, 246, 255),
        );

        // Close button (top right)
        let cl_rect = (498.0, 14.0, 526.0, 42.0);
        let cl_hov = self.hovered_key.as_deref() == Some("close");
        let cl_cx = 512.0 * scale;
        let cl_cy = 28.0 * scale;
        let (cl_in, cl_out) = if cl_hov {
            ([239, 68, 68, 240], [185, 28, 28, 240])
        } else {
            ([44, 68, 122, 225], [30, 48, 92, 225])
        };
        canvas.draw_aa_circle(cl_cx, cl_cy, 10.5 * scale, cl_in, cl_out);
        let dx = 3.8 * scale;
        canvas.draw_aa_segment(
            cl_cx - dx,
            cl_cy - dx,
            cl_cx + dx,
            cl_cy + dx,
            1.8 * scale,
            [244, 248, 255, 250],
        );
        canvas.draw_aa_segment(
            cl_cx - dx,
            cl_cy + dx,
            cl_cx + dx,
            cl_cy - dx,
            1.8 * scale,
            [244, 248, 255, 250],
        );
        self.hit_targets.push(SettingsHitTarget {
            key: "close".to_string(),
            rect: cl_rect,
            kind: SettingsHitKind::Action(SettingsAction::Close),
        });

        canvas.fill_rect_alpha(
            (16.0 * scale) as i32,
            (48.0 * scale) as i32,
            ((w_log - 32.0) * scale) as i32,
            (1.0 * scale).max(1.0) as i32,
            90,
            125,
            195,
            110,
        );

        // Compute modified setting keys & per-tab counts vs defaults (zero-alloc reuse)
        let diff = crate::config_store::compute_settings_diff_counts(&data.cfg);
        self.populate_modified_keys(&data.cfg);

        // Tab bar (y=54..84)
        let tab_specs: [(&'static str, &'static str, usize); 4] = [
            ("tab_0", s.tab_appearance, 0),
            ("tab_1", s.tab_os, 1),
            ("tab_2", s.tab_voice, 2),
            ("tab_3", s.tab_ai, 3),
        ];
        let tab_w = (508.0 - 18.0) / 4.0;
        for (i, (key, label, idx)) in tab_specs.iter().enumerate() {
            let x0 = 16.0 + (i as f64) * (tab_w + 6.0);
            let x1 = x0 + tab_w;
            let y0 = 54.0;
            let y1 = 83.0;
            let is_active = self.active_tab == *idx;
            let is_hov = self.hovered_key.as_deref() == Some(*key);
            let tab_mod = diff.for_tab(*idx);
            let (fill_a, fill_b, brd, txt_rgb) = if is_active {
                (
                    [56, 118, 232, 240],
                    [37, 86, 198, 240],
                    if tab_mod > 0 {
                        [251, 191, 36, 225]
                    } else {
                        [147, 197, 253, 210]
                    },
                    (255, 255, 255),
                )
            } else if is_hov {
                (
                    [36, 55, 98, 225],
                    [28, 43, 78, 225],
                    [110, 155, 230, 165],
                    (230, 240, 255),
                )
            } else {
                (
                    [23, 35, 64, 210],
                    [18, 28, 52, 210],
                    if tab_mod > 0 {
                        [217, 152, 34, 155]
                    } else {
                        [72, 108, 175, 110]
                    },
                    (176, 200, 238),
                )
            };
            canvas.draw_aa_rounded_box(
                (
                    x0 as f32 * scale,
                    y0 as f32 * scale,
                    x1 as f32 * scale,
                    y1 as f32 * scale,
                ),
                8.0 * scale,
                fill_a,
                fill_b,
                1.0 * scale,
                brd,
                brd,
                0.0,
                0.0,
                [0, 0, 0, 0],
                0,
            );
            let badge_w = if tab_mod > 0 { 22.0_f32 } else { 0.0_f32 };
            let avail_w = (x1 - x0) as f32 - badge_w;
            let txt_w = text_renderer.measure_inline_width(label, 11.4 * scale) / scale;
            let tx = x0 as f32 + ((avail_w - txt_w) * 0.5).max(5.0);
            text_renderer.draw_inline_text(
                canvas,
                label,
                (tx * scale).round() as i32,
                ((y0 as f32 + 7.5) * scale).round() as i32,
                ((x0 as f32 + 4.0) * scale).round() as i32,
                ((x1 as f32 - 4.0 - badge_w) * scale).round() as i32,
                11.4 * scale,
                15.5 * scale,
                txt_rgb,
            );
            if tab_mod > 0 {
                let bx1 = x1 as f32 - 5.0;
                let bx0 = bx1 - 18.0;
                let by0 = y0 as f32 + 6.5;
                let by1 = y1 as f32 - 6.5;
                canvas.draw_aa_rounded_box(
                    (bx0 * scale, by0 * scale, bx1 * scale, by1 * scale),
                    7.0 * scale,
                    [245, 158, 11, 240],
                    [217, 119, 6, 240],
                    0.6 * scale,
                    [254, 243, 199, 200],
                    [254, 243, 199, 200],
                    0.0,
                    0.0,
                    [0, 0, 0, 0],
                    0,
                );
                let cnt_txt = if tab_mod > 9 {
                    "9+".to_string()
                } else {
                    tab_mod.to_string()
                };
                let cw = text_renderer.measure_inline_width(&cnt_txt, 9.6 * scale) / scale;
                let cx = bx0 + ((18.0 - cw) * 0.5).max(2.0);
                text_renderer.draw_inline_text(
                    canvas,
                    &cnt_txt,
                    (cx * scale).round() as i32,
                    ((by0 + 2.0) * scale).round() as i32,
                    (bx0 * scale).round() as i32,
                    (bx1 * scale).round() as i32,
                    9.6 * scale,
                    12.5 * scale,
                    (20, 24, 38),
                );
            }
            self.hit_targets.push(SettingsHitTarget {
                key: (*key).to_string(),
                rect: (x0, y0, x1, y1),
                kind: SettingsHitKind::Action(SettingsAction::SelectTab(*idx)),
            });
        }

        // Scrollable Content Viewport -> render into clipped sub-bitmap
        let (vp_x0, vp_y0, vp_x1, vp_y1) = self.vp_rect;
        let vp_w_log = (vp_x1 - vp_x0) as f32;
        let vp_h_log = (vp_y1 - vp_y0) as f32;
        let vp_pw = (vp_w_log * scale).round().max(1.0) as u32;
        let vp_ph = (vp_h_log * scale).round().max(1.0) as u32;
        let mut vp_bmp = std::mem::replace(
            &mut self.scratch_vp_bmp,
            RgbaBitmap {
                width: 0,
                height: 0,
                data: Vec::new(),
            },
        );
        vp_bmp.reset_transparent(vp_pw, vp_ph);

        let content_h = self.measure_content_height(data);
        self.max_scroll_px = (content_h - vp_h_log).max(0.0);
        self.scroll_px = self.scroll_px.clamp(0.0, self.max_scroll_px);

        let right_edge = if self.max_scroll_px > 0.5 { 496.0 } else { 508.0 };
        let mut cur_y = 2.0_f32;
        let mut viewport_hits = Vec::new();

        match self.active_tab {
            0 => {
                cur_y = self.draw_section_header(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    s.hdr_opacity_scale,
                );
                cur_y = self.draw_slider_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "slider_skin_opacity",
                    SliderKind::SkinOpacity,
                    data.cfg.skin_opacity,
                    s.sld_skin_opacity_title,
                    s.sld_skin_opacity_sub,
                    &format!("{}%", (data.cfg.skin_opacity * 100.0).round() as i32),
                    &mut viewport_hits,
                );
                cur_y = self.draw_slider_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "slider_balloon_opacity",
                    SliderKind::BalloonOpacity,
                    data.cfg.balloon_opacity,
                    s.sld_balloon_opacity_title,
                    s.sld_balloon_opacity_sub,
                    &format!("{}%", (data.cfg.balloon_opacity * 100.0).round() as i32),
                    &mut viewport_hits,
                );
                cur_y = self.draw_slider_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "slider_character_scale",
                    SliderKind::CharacterScale,
                    data.cfg.character_scale,
                    s.sld_scale_title,
                    s.sld_scale_sub,
                    &format!("{:.0}%", data.cfg.character_scale * 100.0),
                    &mut viewport_hits,
                );

                cur_y += 6.0;
                cur_y = self.draw_section_header(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    s.hdr_motion_skins,
                );
                cur_y = self.draw_toggle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "tog_opaque_hover",
                    s.tog_opaque_hover,
                    data.cfg.opaque_on_hover,
                    SettingsAction::ToggleOpaqueOnHover,
                    &mut viewport_hits,
                );
                cur_y = self.draw_toggle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "tog_live2d",
                    s.tog_live2d,
                    data.cfg.live2d_motion,
                    SettingsAction::ToggleLive2dMotion,
                    &mut viewport_hits,
                );
                cur_y = self.draw_toggle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "tog_eye_track",
                    s.tog_eye_track,
                    data.cfg.eye_tracking,
                    SettingsAction::ToggleEyeTracking,
                    &mut viewport_hits,
                );
                cur_y = self.draw_toggle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "tog_kero",
                    s.tog_kero,
                    data.cfg.show_kero,
                    SettingsAction::ToggleKero,
                    &mut viewport_hits,
                );
                cur_y = self.draw_cycle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "cyc_shell",
                    s.lbl_shell,
                    &data.active_shell_name,
                    SettingsAction::CycleShell(-1),
                    SettingsAction::CycleShell(1),
                    &mut viewport_hits,
                );
                let _ = self.draw_cycle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "cyc_balloon",
                    s.lbl_balloon,
                    &data.active_balloon_name,
                    SettingsAction::CycleBalloon(-1),
                    SettingsAction::CycleBalloon(1),
                    &mut viewport_hits,
                );
            }
            1 => {
                cur_y = self.draw_section_header(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    s.hdr_desktop_behavior,
                );
                cur_y = self.draw_cycle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "cyc_ui_lang",
                    s.lbl_ui_language,
                    &data.ui_language_label,
                    SettingsAction::CycleUiLanguage(-1),
                    SettingsAction::CycleUiLanguage(1),
                    &mut viewport_hits,
                );
                cur_y = self.draw_toggle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "tog_aot",
                    s.tog_always_on_top,
                    data.cfg.always_on_top,
                    SettingsAction::ToggleAlwaysOnTop,
                    &mut viewport_hits,
                );
                cur_y = self.draw_toggle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "tog_click_through",
                    s.tog_click_through,
                    data.cfg.click_through_mode,
                    SettingsAction::ToggleClickThrough,
                    &mut viewport_hits,
                );
                cur_y = self.draw_toggle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "tog_lock_pos",
                    s.tog_lock_pos,
                    data.cfg.lock_position,
                    SettingsAction::ToggleLockPosition,
                    &mut viewport_hits,
                );
                cur_y = self.draw_toggle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "tog_snap_bottom",
                    s.tog_snap_bottom,
                    data.cfg.snap_to_bottom,
                    SettingsAction::ToggleSnapToBottom,
                    &mut viewport_hits,
                );
                cur_y = self.draw_toggle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "tog_chime",
                    s.tog_hourly_chime,
                    data.cfg.hourly_chime,
                    SettingsAction::ToggleHourlyChime,
                    &mut viewport_hits,
                );
                cur_y = self.draw_action_button_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "btn_reset_pos",
                    s.btn_reset_pos,
                    SettingsAction::ResetPositions,
                    &mut viewport_hits,
                );

                cur_y += 6.0;
                cur_y = self.draw_section_header(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    s.hdr_focus_accessories,
                );
                cur_y = self.draw_toggle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "tog_quiet_mode",
                    s.tog_quiet_mode,
                    data.cfg.quiet_mode,
                    SettingsAction::ToggleQuietMode,
                    &mut viewport_hits,
                );
                cur_y = self.draw_toggle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "tog_auto_hide_fs",
                    s.tog_auto_hide_fs,
                    data.cfg.auto_hide_on_fullscreen,
                    SettingsAction::ToggleAutoHideFullscreen,
                    &mut viewport_hits,
                );
                let hide_lbl = if data.characters_hidden {
                    s.btn_show_chars
                } else {
                    s.btn_hide_chars
                };
                cur_y = self.draw_dual_action_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "btn_hide_chars",
                    hide_lbl,
                    SettingsAction::ToggleHideCharacters,
                    "btn_next_monitor",
                    s.btn_next_monitor,
                    SettingsAction::MoveNextMonitor,
                    &mut viewport_hits,
                );
                cur_y = self.draw_cycle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "cyc_pomodoro_preset",
                    s.lbl_pomodoro_preset,
                    &data.pomodoro_preset_label,
                    SettingsAction::CyclePomodoroPreset(-1),
                    SettingsAction::CyclePomodoroPreset(1),
                    &mut viewport_hits,
                );
                cur_y = self.draw_dual_action_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "btn_pomo_toggle",
                    &data.pomodoro_button_label,
                    SettingsAction::TogglePomodoro,
                    "btn_pomo_stop",
                    s.btn_pomo_stop,
                    SettingsAction::StopPomodoro,
                    &mut viewport_hits,
                );
                cur_y = self.draw_info_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    s.lbl_focus_streak,
                    &data.focus_summary_label,
                );
                cur_y = self.draw_dual_action_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "btn_focus_report",
                    s.btn_focus_report,
                    SettingsAction::ShowFocusReport,
                    "btn_pomo_skip",
                    s.btn_pomo_skip,
                    SettingsAction::SkipPomodoro,
                    &mut viewport_hits,
                );
                cur_y = self.draw_dual_action_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "btn_show_backlog",
                    s.btn_show_backlog,
                    SettingsAction::ShowBacklog,
                    "btn_copy_last",
                    s.btn_copy_last,
                    SettingsAction::CopyLastReply,
                    &mut viewport_hits,
                );
                cur_y = self.draw_toggle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "tog_autostart",
                    s.tog_autostart,
                    data.cfg.auto_start_at_login,
                    SettingsAction::ToggleAutoStart,
                    &mut viewport_hits,
                );
                cur_y = self.draw_cycle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "cyc_power_save",
                    s.lbl_power_save,
                    &data.power_save_label,
                    SettingsAction::CyclePowerSaveMode(-1),
                    SettingsAction::CyclePowerSaveMode(1),
                    &mut viewport_hits,
                );
                cur_y = self.draw_toggle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "tog_low_batt_alert",
                    s.tog_low_batt_alert,
                    data.cfg.low_battery_alert,
                    SettingsAction::ToggleLowBatteryAlert,
                    &mut viewport_hits,
                );

                cur_y += 6.0;
                cur_y = self.draw_section_header(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    s.sec_calendar_hdr,
                );
                cur_y = self.draw_toggle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "tog_cal_enabled",
                    s.tgl_cal_enabled,
                    data.cfg.calendar_enabled,
                    SettingsAction::ToggleCalendarEnabled,
                    &mut viewport_hits,
                );
                cur_y = self.draw_toggle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "tog_cal_os_native",
                    s.tgl_cal_os_native,
                    data.cfg.calendar_use_os_native,
                    SettingsAction::ToggleCalendarOsNative,
                    &mut viewport_hits,
                );
                cur_y = self.draw_cycle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "cyc_cal_briefing",
                    s.cyc_cal_briefing,
                    &data.calendar_briefing_label,
                    SettingsAction::CycleCalendarBriefing(-1),
                    SettingsAction::CycleCalendarBriefing(1),
                    &mut viewport_hits,
                );
                cur_y = self.draw_cycle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "cyc_cal_travel",
                    s.cyc_cal_travel,
                    &data.calendar_travel_label,
                    SettingsAction::CycleCalendarTravelMins(-1),
                    SettingsAction::CycleCalendarTravelMins(1),
                    &mut viewport_hits,
                );
                cur_y = self.draw_dual_action_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "btn_cal_paste",
                    s.btn_cal_paste_ics,
                    SettingsAction::PasteCalendarIcsUrl,
                    "btn_cal_sync",
                    s.btn_cal_sync_now,
                    SettingsAction::SyncCalendarNow,
                    &mut viewport_hits,
                );
                cur_y = self.draw_action_button_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "btn_cal_agenda",
                    &format!("{} ({})", s.btn_cal_show_agenda, data.calendar_status_summary),
                    SettingsAction::ShowCalendarAgenda,
                    &mut viewport_hits,
                );

                cur_y += 6.0;
                #[cfg(target_os = "macos")]
                let os_order = ["macos", "windows", "linux"];
                #[cfg(target_os = "windows")]
                let os_order = ["windows", "macos", "linux"];
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                let os_order = ["linux", "macos", "windows"];

                for os_id in os_order {
                    match os_id {
                        "macos" => {
                            let hdr = if cfg!(target_os = "macos") {
                                s.os_hdr_macos_cur
                            } else {
                                s.os_hdr_macos_shared
                            };
                            cur_y = self.draw_section_header(
                                &mut vp_bmp,
                                text_renderer,
                                scale,
                                cur_y,
                                right_edge,
                                hdr,
                            );
                            cur_y = self.draw_toggle_row(
                                &mut vp_bmp,
                                text_renderer,
                                scale,
                                cur_y,
                                right_edge,
                                "tog_mac_first_mouse",
                                s.tog_mac_first_mouse,
                                data.cfg.macos_accept_first_mouse,
                                SettingsAction::ToggleMacosAcceptFirstMouse,
                                &mut viewport_hits,
                            );
                            cur_y = self.draw_toggle_row(
                                &mut vp_bmp,
                                text_renderer,
                                scale,
                                cur_y,
                                right_edge,
                                "tog_mac_shadow",
                                s.tog_mac_shadow,
                                data.cfg.macos_window_shadow,
                                SettingsAction::ToggleMacosShadow,
                                &mut viewport_hits,
                            );
                            cur_y = self.draw_toggle_row(
                                &mut vp_bmp,
                                text_renderer,
                                scale,
                                cur_y,
                                right_edge,
                                "tog_mac_dock",
                                s.tog_mac_dock,
                                data.cfg.macos_show_in_dock,
                                SettingsAction::ToggleMacosDock,
                                &mut viewport_hits,
                            );
                        }
                        "windows" => {
                            let hdr = if cfg!(target_os = "windows") {
                                s.os_hdr_win_cur
                            } else {
                                s.os_hdr_win_shared
                            };
                            cur_y = self.draw_section_header(
                                &mut vp_bmp,
                                text_renderer,
                                scale,
                                cur_y,
                                right_edge,
                                hdr,
                            );
                            cur_y = self.draw_toggle_row(
                                &mut vp_bmp,
                                text_renderer,
                                scale,
                                cur_y,
                                right_edge,
                                "tog_win_skip_taskbar",
                                s.tog_win_skip_taskbar,
                                data.cfg.windows_skip_taskbar,
                                SettingsAction::ToggleWindowsSkipTaskbar,
                                &mut viewport_hits,
                            );
                            cur_y = self.draw_toggle_row(
                                &mut vp_bmp,
                                text_renderer,
                                scale,
                                cur_y,
                                right_edge,
                                "tog_win_shadow",
                                s.tog_win_shadow,
                                data.cfg.windows_undecorated_shadow,
                                SettingsAction::ToggleWindowsShadow,
                                &mut viewport_hits,
                            );
                        }
                        _ => {
                            let hdr = if !cfg!(any(target_os = "macos", target_os = "windows")) {
                                s.os_hdr_linux_cur
                            } else {
                                s.os_hdr_linux_shared
                            };
                            cur_y = self.draw_section_header(
                                &mut vp_bmp,
                                text_renderer,
                                scale,
                                cur_y,
                                right_edge,
                                hdr,
                            );
                            cur_y = self.draw_toggle_row(
                                &mut vp_bmp,
                                text_renderer,
                                scale,
                                cur_y,
                                right_edge,
                                "tog_lin_x11",
                                s.tog_linux_x11,
                                data.cfg.linux_prefer_x11,
                                SettingsAction::ToggleLinuxPreferX11,
                                &mut viewport_hits,
                            );
                            cur_y = self.draw_toggle_row(
                                &mut vp_bmp,
                                text_renderer,
                                scale,
                                cur_y,
                                right_edge,
                                "tog_lin_workarea",
                                s.tog_linux_workarea,
                                data.cfg.linux_respect_workarea,
                                SettingsAction::ToggleLinuxWorkarea,
                                &mut viewport_hits,
                            );
                        }
                    }
                }
                let _ = cur_y;
            }
            2 => {
                cur_y = self.draw_section_header(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    s.hdr_voice_tts,
                );
                cur_y = self.draw_toggle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "tog_voice_tts",
                    s.tog_voice_tts,
                    data.cfg.voice_tts,
                    SettingsAction::ToggleVoiceTts,
                    &mut viewport_hits,
                );
                cur_y = self.draw_cycle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "cyc_tts_engine",
                    s.lbl_tts_engine,
                    &data.tts_engine_label,
                    SettingsAction::CycleTtsEngine(-1),
                    SettingsAction::CycleTtsEngine(1),
                    &mut viewport_hits,
                );
                cur_y = self.draw_cycle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "cyc_sakura_voice",
                    s.lbl_sakura_voice,
                    &data.sakura_voice_label,
                    SettingsAction::CycleSakuraVoice(-1),
                    SettingsAction::CycleSakuraVoice(1),
                    &mut viewport_hits,
                );
                cur_y = self.draw_cycle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "cyc_kero_voice",
                    s.lbl_kero_voice,
                    &data.kero_voice_label,
                    SettingsAction::CycleKeroVoice(-1),
                    SettingsAction::CycleKeroVoice(1),
                    &mut viewport_hits,
                );
                cur_y = self.draw_dual_action_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "btn_preview_sakura",
                    s.btn_preview_sakura,
                    SettingsAction::PreviewVoice(0),
                    "btn_preview_kero",
                    s.btn_preview_kero,
                    SettingsAction::PreviewVoice(1),
                    &mut viewport_hits,
                );
                cur_y = self.draw_cycle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "cyc_kero_arch",
                    s.lbl_kero_arch,
                    &data.kero_archetype_label,
                    SettingsAction::CycleKeroArchetype(-1),
                    SettingsAction::CycleKeroArchetype(1),
                    &mut viewport_hits,
                );
                cur_y = self.draw_cycle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "cyc_kindle_tts_engine",
                    s.lbl_kindle_tts_engine,
                    &data.kindle_tts_engine_label,
                    SettingsAction::CycleKindleTtsEngine(-1),
                    SettingsAction::CycleKindleTtsEngine(1),
                    &mut viewport_hits,
                );
                cur_y = self.draw_cycle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "cyc_kindle_voice",
                    s.lbl_kindle_voice,
                    &data.kindle_voice_label,
                    SettingsAction::CycleKindleVoice(-1),
                    SettingsAction::CycleKindleVoice(1),
                    &mut viewport_hits,
                );
                let spd_txt = format!("{:.2}x", data.cfg.voice_speed);
                cur_y = self.draw_slider_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "slider_voice_speed",
                    SliderKind::VoiceSpeed,
                    data.cfg.voice_speed,
                    s.sld_voice_speed_title,
                    s.sld_voice_speed_sub,
                    &spd_txt,
                    &mut viewport_hits,
                );
                let inton_txt = format!("{:.2}", data.cfg.voice_intonation);
                cur_y = self.draw_slider_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "slider_voice_inton",
                    SliderKind::VoiceIntonation,
                    data.cfg.voice_intonation,
                    s.sld_voice_inton_title,
                    s.sld_voice_inton_sub,
                    &inton_txt,
                    &mut viewport_hits,
                );

                // Installed AIVM voice models with Delete button for user-installed models
                cur_y = self.draw_section_header(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y + 4.0,
                    right_edge,
                    s.hdr_installed_models,
                );
                if let Some(ref busy) = data.aivm_busy_label {
                    cur_y = self.draw_info_row(
                        &mut vp_bmp,
                        text_renderer,
                        scale,
                        cur_y,
                        right_edge,
                        "⏳",
                        busy,
                    );
                }
                if data.installed_aivm_models.is_empty() {
                    cur_y = self.draw_info_row(
                        &mut vp_bmp,
                        text_renderer,
                        scale,
                        cur_y,
                        right_edge,
                        s.lbl_note,
                        s.lbl_no_aivm_models,
                    );
                } else {
                    for m in &data.installed_aivm_models {
                        let key = format!("del_aivm_{}", m.uuid);
                        let act = if m.is_default_model {
                            None
                        } else {
                            Some(SettingsAction::UninstallAivmModel(
                                m.uuid.clone(),
                                m.name.clone(),
                            ))
                        };
                        let btn_lbl = if m.is_default_model {
                            s.badge_builtin
                        } else {
                            s.btn_delete_model
                        };
                        cur_y = self.draw_model_action_row(
                            &mut vp_bmp,
                            text_renderer,
                            scale,
                            cur_y,
                            right_edge,
                            key,
                            &m.name,
                            btn_lbl,
                            !m.is_default_model,
                            act,
                            &mut viewport_hits,
                        );
                    }
                }

                // Recommended natural voices not yet installed
                let uninst: Vec<&crate::companion_extras::AivmCatalogModel> =
                    crate::companion_extras::CURATED_AIVISHUB_MODELS
                        .iter()
                        .filter(|c| {
                            !data
                                .installed_aivm_models
                                .iter()
                                .any(|inst| inst.uuid.eq_ignore_ascii_case(c.uuid))
                        })
                        .collect();
                if !uninst.is_empty() {
                    cur_y = self.draw_section_header(
                        &mut vp_bmp,
                        text_renderer,
                        scale,
                        cur_y + 4.0,
                        right_edge,
                        s.hdr_recommended_voices,
                    );
                    for c in uninst {
                        let key = format!("add_aivm_{}", c.uuid);
                        cur_y = self.draw_model_action_row(
                            &mut vp_bmp,
                            text_renderer,
                            scale,
                            cur_y,
                            right_edge,
                            key,
                            c.menu_label,
                            s.btn_install_model,
                            false,
                            Some(SettingsAction::InstallAivmModel(
                                c.uuid.to_string(),
                                c.name.to_string(),
                            )),
                            &mut viewport_hits,
                        );
                    }
                }
                let _ = cur_y;
            }
            _ => {
                cur_y = self.draw_section_header(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    s.hdr_ai_tools,
                );
                cur_y = self.draw_cycle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "cyc_provider",
                    s.lbl_provider,
                    &data.provider_label,
                    SettingsAction::CycleProvider(-1),
                    SettingsAction::CycleProvider(1),
                    &mut viewport_hits,
                );
                cur_y = self.draw_info_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    s.lbl_model_api,
                    &format!(
                        "{} · HTTP :{} / SSTP :{}",
                        data.cfg.model, data.cfg.http_port, data.cfg.sstp_tcp_port
                    ),
                );
                let setup_btn_label = if data.local_ai_setup_busy {
                    s.btn_setup_local_ai_busy
                } else {
                    s.btn_setup_local_ai
                };
                cur_y = self.draw_action_button_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "btn_setup_local_ai",
                    setup_btn_label,
                    SettingsAction::SetupLocalAi,
                    &mut viewport_hits,
                );
                cur_y = self.draw_info_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    s.lbl_best_free_ai,
                    &data.recommended_local_ai_hint,
                );
                cur_y = self.draw_action_button_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "btn_hw_advisor",
                    s.btn_hw_advisor,
                    SettingsAction::OpenHwAdvisor,
                    &mut viewport_hits,
                );
                cur_y += 6.0;
                cur_y = self.draw_section_header(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    s.hdr_autotalk_news,
                );
                let autotalk_lbl = format_seconds(data.ui_lang, data.cfg.auto_talk_interval_sec);
                cur_y = self.draw_slider_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "sld_autotalk",
                    SliderKind::AutoTalkInterval,
                    data.cfg.auto_talk_interval_sec as f32,
                    s.sld_autotalk_title,
                    s.sld_autotalk_sub,
                    &autotalk_lbl,
                    &mut viewport_hits,
                );
                let weight_lbl = format!(
                    "{}%",
                    (data.cfg.interest_news_weight * 100.0).round() as i32
                );
                cur_y = self.draw_slider_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "sld_interest_weight",
                    SliderKind::InterestWeight,
                    data.cfg.interest_news_weight,
                    s.sld_weight_title,
                    s.sld_weight_sub,
                    &weight_lbl,
                    &mut viewport_hits,
                );
                cur_y = self.draw_info_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    s.lbl_saved_interests,
                    &data.interests_summary,
                );
                cur_y = self.draw_action_button_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "btn_clear_interests",
                    s.btn_clear_interests,
                    SettingsAction::ClearInterests,
                    &mut viewport_hits,
                );
                cur_y = self.draw_toggle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "tog_tools",
                    s.tog_tools,
                    data.cfg.enable_tools,
                    SettingsAction::ToggleEnableTools,
                    &mut viewport_hits,
                );
                cur_y = self.draw_toggle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "tog_clip",
                    s.tog_clipboard,
                    data.cfg.enable_clipboard_tool,
                    SettingsAction::ToggleEnableClipboard,
                    &mut viewport_hits,
                );
                let router_lbl = format_routing_model_label(
                    data.ui_lang,
                    &data.cfg.router_model,
                    "Auto (FunctionGemma)",
                    true,
                );
                cur_y = self.draw_cycle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "cyc_router_model",
                    s.lbl_router_model,
                    &router_lbl,
                    SettingsAction::CycleRouterModel(-1),
                    SettingsAction::CycleRouterModel(1),
                    &mut viewport_hits,
                );
                let coding_lbl = format_routing_model_label(
                    data.ui_lang,
                    &data.cfg.coding_model,
                    "Auto (Devstral)",
                    false,
                );
                cur_y = self.draw_cycle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "cyc_coding_model",
                    s.lbl_coding_model,
                    &coding_lbl,
                    SettingsAction::CycleCodingModel(-1),
                    SettingsAction::CycleCodingModel(1),
                    &mut viewport_hits,
                );
                let reasoning_lbl = format_routing_model_label(
                    data.ui_lang,
                    &data.cfg.reasoning_model,
                    "Auto (31B / GPT-OSS)",
                    false,
                );
                cur_y = self.draw_cycle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "cyc_reasoning_model",
                    s.lbl_reasoning_model,
                    &reasoning_lbl,
                    SettingsAction::CycleReasoningModel(-1),
                    SettingsAction::CycleReasoningModel(1),
                    &mut viewport_hits,
                );
                let cloud_lbl = format_cloud_fallback_label(&data.cfg.cloud_fallback);
                cur_y = self.draw_cycle_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "cyc_cloud_fallback",
                    s.lbl_cloud_fallback,
                    &cloud_lbl,
                    SettingsAction::CycleCloudFallback(-1),
                    SettingsAction::CycleCloudFallback(1),
                    &mut viewport_hits,
                );

                cur_y += 6.0;
                cur_y = self.draw_section_header(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    s.hdr_storage,
                );
                cur_y = self.draw_info_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    s.lbl_json_path,
                    &data.config_path_display,
                );
                let _ = self.draw_dual_action_row(
                    &mut vp_bmp,
                    text_renderer,
                    scale,
                    cur_y,
                    right_edge,
                    "btn_open_cfg_dir",
                    s.btn_open_cfg_dir,
                    SettingsAction::OpenConfigFolder,
                    "btn_clear_hist",
                    s.btn_clear_hist,
                    SettingsAction::ClearHistory,
                    &mut viewport_hits,
                );
            }
        }

        // Viewport scrollbar
        if self.max_scroll_px > 0.5 && content_h > vp_h_log {
            let track_x = 502.0 * scale;
            let track_w = 5.0 * scale;
            let track_y0 = 4.0 * scale;
            let track_h = (vp_h_log - 8.0) * scale;
            vp_bmp.draw_aa_rounded_box(
                (track_x, track_y0, track_x + track_w, track_y0 + track_h),
                track_w * 0.5,
                [148, 163, 184, 50],
                [148, 163, 184, 50],
                0.0,
                [0, 0, 0, 0],
                [0, 0, 0, 0],
                0.0,
                0.0,
                [0, 0, 0, 0],
                0,
            );
            let frac_vis = (vp_h_log / content_h).clamp(0.12, 0.95);
            let thumb_h = (track_h * frac_vis).max(24.0 * scale);
            let frac_pos = (self.scroll_px / self.max_scroll_px).clamp(0.0, 1.0);
            let thumb_y0 = track_y0 + frac_pos * (track_h - thumb_h);
            vp_bmp.draw_aa_rounded_box(
                (track_x, thumb_y0, track_x + track_w, thumb_y0 + thumb_h),
                track_w * 0.5,
                [125, 185, 255, 225],
                [59, 130, 246, 225],
                0.0,
                [0, 0, 0, 0],
                [0, 0, 0, 0],
                0.0,
                0.0,
                [0, 0, 0, 0],
                0,
            );
        }

        // Translate viewport hit rects into window logical coords clipped to viewport bounds
        for mut ht in viewport_hits {
            ht.rect.0 += vp_x0;
            ht.rect.1 = (ht.rect.1 + vp_y0).max(vp_y0);
            ht.rect.2 += vp_x0;
            ht.rect.3 = (ht.rect.3 + vp_y0).min(vp_y1);
            if let SettingsHitKind::Slider {
                ref mut track_x0,
                ref mut track_x1,
                ..
            } = ht.kind
            {
                *track_x0 += vp_x0;
                *track_x1 += vp_x0;
            }
            if ht.rect.3 > ht.rect.1 + 4.0 && ht.rect.2 > ht.rect.0 + 4.0 {
                self.hit_targets.push(ht);
            }
        }

        canvas.alpha_composite(
            &vp_bmp,
            (vp_x0 as f32 * scale).round() as i32,
            (vp_y0 as f32 * scale).round() as i32,
        );
        self.scratch_vp_bmp = vp_bmp;

        // Footer bar (y=426..470)
        canvas.fill_rect_alpha(
            (16.0 * scale) as i32,
            (426.0 * scale) as i32,
            ((w_log - 32.0) * scale) as i32,
            (1.0 * scale).max(1.0) as i32,
            90,
            125,
            195,
            110,
        );
        let footer_text = if diff.total > 0 {
            match data.ui_lang {
                UiLang::Ko => format!("● 변경 {}건 · 자동 저장됨", diff.total),
                UiLang::Ja => format!("● 変更 {}件 · 自動保存済", diff.total),
                UiLang::En => format!("● {} modified · Auto-Saved", diff.total),
            }
        } else {
            s.footer_autosave.to_string()
        };
        let footer_col = if diff.total > 0 {
            (253, 211, 77)
        } else {
            (147, 197, 253)
        };
        text_renderer.draw_inline_text(
            canvas,
            &footer_text,
            (18.0 * scale).round() as i32,
            (440.0 * scale).round() as i32,
            (16.0 * scale).round() as i32,
            (242.0 * scale).round() as i32,
            10.5 * scale,
            14.5 * scale,
            footer_col,
        );

        // Per-tab safe reset button [↺ 이 탭 복원]
        let active_tab_mod = diff.for_tab(self.active_tab);
        let tab_rst_rect = (248.0, 433.0, 376.0, 461.0);
        let tab_rst_hov = self.hovered_key.as_deref() == Some("btn_reset_tab");
        let (tr_a, tr_b, tr_brd, tr_txt) = if tab_rst_hov {
            (
                [180, 114, 24, 235],
                [146, 86, 16, 235],
                [253, 224, 71, 220],
                (255, 250, 235),
            )
        } else if active_tab_mod > 0 {
            (
                [66, 52, 28, 230],
                [50, 38, 20, 230],
                [245, 158, 11, 195],
                (254, 235, 168),
            )
        } else {
            (
                [26, 38, 66, 215],
                [20, 30, 54, 215],
                [76, 110, 175, 130],
                (176, 198, 232),
            )
        };
        canvas.draw_aa_rounded_box(
            (
                tab_rst_rect.0 as f32 * scale,
                tab_rst_rect.1 as f32 * scale,
                tab_rst_rect.2 as f32 * scale,
                tab_rst_rect.3 as f32 * scale,
            ),
            8.0 * scale,
            tr_a,
            tr_b,
            1.0 * scale,
            tr_brd,
            tr_brd,
            0.0,
            0.0,
            [0, 0, 0, 0],
            0,
        );
        let tab_rst_lbl = s.btn_reset_tab;
        let trw = text_renderer.measure_inline_width(tab_rst_lbl, 10.6 * scale) / scale;
        let trx = tab_rst_rect.0 as f32 + (((tab_rst_rect.2 - tab_rst_rect.0) as f32 - trw) * 0.5).max(5.0);
        text_renderer.draw_inline_text(
            canvas,
            tab_rst_lbl,
            (trx * scale).round() as i32,
            ((tab_rst_rect.1 as f32 + 7.8) * scale).round() as i32,
            ((tab_rst_rect.0 as f32 + 4.0) * scale).round() as i32,
            ((tab_rst_rect.2 as f32 - 4.0) * scale).round() as i32,
            10.6 * scale,
            14.5 * scale,
            tr_txt,
        );
        self.hit_targets.push(SettingsHitTarget {
            key: "btn_reset_tab".to_string(),
            rect: tab_rst_rect,
            kind: SettingsHitKind::Action(SettingsAction::ResetTab(self.active_tab)),
        });

        let rst_rect = (384.0, 433.0, 524.0, 461.0);
        let rst_hov = self.hovered_key.as_deref() == Some("btn_reset_defaults");
        let (r_a, r_b, r_brd) = if rst_hov {
            ([62, 92, 165, 235], [44, 68, 128, 235], [147, 197, 253, 210])
        } else {
            ([30, 44, 78, 225], [22, 34, 62, 225], [96, 142, 218, 155])
        };
        canvas.draw_aa_rounded_box(
            (
                rst_rect.0 as f32 * scale,
                rst_rect.1 as f32 * scale,
                rst_rect.2 as f32 * scale,
                rst_rect.3 as f32 * scale,
            ),
            8.0 * scale,
            r_a,
            r_b,
            1.0 * scale,
            r_brd,
            r_brd,
            0.0,
            0.0,
            [0, 0, 0, 0],
            0,
        );
        let rst_lbl = s.btn_reset_defaults;
        let rw = text_renderer.measure_inline_width(rst_lbl, 10.6 * scale) / scale;
        let rx = rst_rect.0 as f32 + (((rst_rect.2 - rst_rect.0) as f32 - rw) * 0.5).max(5.0);
        text_renderer.draw_inline_text(
            canvas,
            rst_lbl,
            (rx * scale).round() as i32,
            ((rst_rect.1 as f32 + 7.8) * scale).round() as i32,
            ((rst_rect.0 as f32 + 4.0) * scale).round() as i32,
            ((rst_rect.2 as f32 - 4.0) * scale).round() as i32,
            10.6 * scale,
            14.5 * scale,
            (236, 244, 255),
        );
        self.hit_targets.push(SettingsHitTarget {
            key: "btn_reset_defaults".to_string(),
            rect: rst_rect,
            kind: SettingsHitKind::Action(SettingsAction::ResetDefaults),
        });
    }

    fn populate_modified_keys(&mut self, cfg: &AgentConfig) {
        self.modified_keys.clear();
        let d = crate::config_store::default_agent_config();
        let fdiff = |a: f32, b: f32| (a - b).abs() > 0.005;
        let mut push_if = |cond: bool, k: &'static str| {
            if cond {
                self.modified_keys.push(k);
            }
        };
        push_if(fdiff(cfg.skin_opacity, d.skin_opacity), "slider_skin_opacity");
        push_if(fdiff(cfg.balloon_opacity, d.balloon_opacity), "slider_balloon_opacity");
        push_if(fdiff(cfg.character_scale, d.character_scale), "slider_character_scale");
        push_if(cfg.opaque_on_hover != d.opaque_on_hover, "tog_opaque_hover");
        push_if(cfg.live2d_motion != d.live2d_motion, "tog_live2d");
        push_if(cfg.eye_tracking != d.eye_tracking, "tog_eye_track");
        push_if(cfg.show_kero != d.show_kero, "tog_kero");
        push_if(cfg.active_shell_id != d.active_shell_id, "cyc_shell");
        push_if(cfg.active_balloon_id != d.active_balloon_id, "cyc_balloon");

        push_if(cfg.ui_language != d.ui_language, "cyc_ui_lang");
        push_if(cfg.always_on_top != d.always_on_top, "tog_aot");
        push_if(cfg.click_through_mode != d.click_through_mode, "tog_click_through");
        push_if(cfg.lock_position != d.lock_position, "tog_lock_pos");
        push_if(cfg.snap_to_bottom != d.snap_to_bottom, "tog_snap_bottom");
        push_if(cfg.hourly_chime != d.hourly_chime, "tog_chime");
        push_if(cfg.quiet_mode != d.quiet_mode, "tog_quiet_mode");
        push_if(cfg.auto_hide_on_fullscreen != d.auto_hide_on_fullscreen, "tog_auto_hide_fs");
        push_if(cfg.pomodoro_preset_idx != d.pomodoro_preset_idx, "cyc_pomodoro_preset");
        push_if(cfg.auto_start_at_login != d.auto_start_at_login, "tog_autostart");
        push_if(cfg.power_save_mode != d.power_save_mode, "cyc_power_save");
        push_if(cfg.low_battery_alert != d.low_battery_alert, "tog_low_batt_alert");
        push_if(cfg.calendar_enabled != d.calendar_enabled, "tog_cal_enabled");
        push_if(cfg.calendar_use_os_native != d.calendar_use_os_native, "tog_cal_os_native");
        push_if(cfg.calendar_briefing_interval_mins != d.calendar_briefing_interval_mins, "cyc_cal_briefing");
        push_if(cfg.calendar_default_travel_mins != d.calendar_default_travel_mins, "cyc_cal_travel");
        push_if(cfg.macos_accept_first_mouse != d.macos_accept_first_mouse, "tog_mac_first_mouse");
        push_if(cfg.macos_window_shadow != d.macos_window_shadow, "tog_mac_shadow");
        push_if(cfg.macos_show_in_dock != d.macos_show_in_dock, "tog_mac_dock");
        push_if(cfg.windows_skip_taskbar != d.windows_skip_taskbar, "tog_win_skip_taskbar");
        push_if(cfg.windows_undecorated_shadow != d.windows_undecorated_shadow, "tog_win_shadow");
        push_if(cfg.linux_prefer_x11 != d.linux_prefer_x11, "tog_lin_x11");
        push_if(cfg.linux_respect_workarea != d.linux_respect_workarea, "tog_lin_workarea");

        push_if(cfg.voice_tts != d.voice_tts, "tog_voice_tts");
        push_if(cfg.tts_engine != d.tts_engine, "cyc_tts_engine");
        push_if(cfg.kindle_tts_engine != d.kindle_tts_engine, "cyc_kindle_tts_engine");
        push_if(fdiff(cfg.voice_speed, d.voice_speed), "slider_voice_speed");
        push_if(fdiff(cfg.voice_intonation, d.voice_intonation), "slider_voice_inton");

        push_if(cfg.provider != d.provider, "cyc_provider");
        push_if(cfg.auto_talk_interval_sec != d.auto_talk_interval_sec, "sld_autotalk");
        push_if(fdiff(cfg.interest_news_weight, d.interest_news_weight), "sld_interest_weight");
        push_if(cfg.enable_tools != d.enable_tools, "tog_tools");
        push_if(cfg.enable_clipboard_tool != d.enable_clipboard_tool, "tog_clip");
        push_if(cfg.router_model != d.router_model, "cyc_router_model");
        push_if(cfg.coding_model != d.coding_model, "cyc_coding_model");
        push_if(cfg.reasoning_model != d.reasoning_model, "cyc_reasoning_model");
        push_if(cfg.cloud_fallback != d.cloud_fallback, "cyc_cloud_fallback");
    }

    fn is_row_modified(&self, key: &str) -> bool {
        self.modified_keys.iter().any(|&k| k == key)
    }

    fn draw_modified_accent(bmp: &mut RgbaBitmap, vy: f32, card_h: f32, scale: f32) {
        bmp.fill_rect_alpha(
            (3.0 * scale).round() as i32,
            ((vy + 5.0) * scale).round() as i32,
            (3.0 * scale).round().max(2.0) as i32,
            ((card_h - 10.0) * scale).round().max(4.0) as i32,
            251,
            191,
            36,
            235,
        );
    }

    fn measure_content_height(&self, data: &SettingsPanelData) -> f32 {
        match self.active_tab {
            0 => 24.0 + 3.0 * 52.0 + 10.0 + 24.0 + 4.0 * 40.0 + 2.0 * 42.0 + 12.0,
            1 => {
                (24.0 + 42.0 + 5.0 * 40.0 + 42.0)
                    + (6.0 + 24.0 + 4.0 * 40.0 + 5.0 * 42.0)
                    + (6.0 + 3.0 * 24.0 + 7.0 * 40.0)
                    + 14.0
            }
            2 => {
                let installed_rows = data.installed_aivm_models.len().max(1) as f32;
                let uninst_count = crate::companion_extras::CURATED_AIVISHUB_MODELS
                    .iter()
                    .filter(|c| {
                        !data
                            .installed_aivm_models
                            .iter()
                            .any(|inst| inst.uuid.eq_ignore_ascii_case(c.uuid))
                    })
                    .count() as f32;
                let busy_h = if data.aivm_busy_label.is_some() { 42.0 } else { 0.0 };
                let uninst_h = if uninst_count > 0.0 {
                    28.0 + uninst_count * 40.0
                } else {
                    0.0
                };
                24.0 + 40.0 + 5.0 * 42.0 + 2.0 * 52.0 + 28.0 + busy_h + installed_rows * 40.0 + uninst_h + 16.0
            }
            _ => 826.0,
        }
    }

    fn draw_section_header(
        &self,
        bmp: &mut RgbaBitmap,
        tr: &mut TextRenderer,
        scale: f32,
        y: f32,
        right_edge: f32,
        title: &str,
    ) -> f32 {
        let vy = y - self.scroll_px;
        if vy + 24.0 > 0.0 && vy < (bmp.height as f32) / scale {
            tr.draw_inline_text(
                bmp,
                title,
                (6.0 * scale).round() as i32,
                ((vy + 5.0) * scale).round() as i32,
                (4.0 * scale).round() as i32,
                ((right_edge - 4.0) * scale).round() as i32,
                11.0 * scale,
                14.5 * scale,
                (125, 195, 255),
            );
        }
        y + 24.0
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_slider_row(
        &self,
        bmp: &mut RgbaBitmap,
        tr: &mut TextRenderer,
        scale: f32,
        y: f32,
        right_edge: f32,
        key: &'static str,
        kind: SliderKind,
        value: f32,
        title: &str,
        subtitle: &str,
        value_text: &str,
        hits: &mut Vec<SettingsHitTarget>,
    ) -> f32 {
        let card_h = 46.0_f32;
        let vy = y - self.scroll_px;
        let vp_h = (bmp.height as f32) / scale;
        let track_x0 = 224.0_f32;
        let track_x1 = right_edge - 66.0;
        if vy + card_h > 0.0 && vy < vp_h {
            let hov = self.hovered_key.as_deref() == Some(key)
                || self.dragging_slider.is_some_and(|(k, _, _)| k == kind);
            let is_mod = self.is_row_modified(key);
            let brd = if hov {
                [110, 175, 250, 195]
            } else if is_mod {
                [245, 158, 11, 160]
            } else {
                [70, 110, 185, 115]
            };
            bmp.draw_aa_rounded_box(
                (
                    2.0 * scale,
                    vy * scale,
                    right_edge * scale,
                    (vy + card_h) * scale,
                ),
                9.0 * scale,
                [24, 35, 64, 225],
                [18, 28, 52, 232],
                1.0 * scale,
                brd,
                brd,
                0.0,
                0.0,
                [0, 0, 0, 0],
                0,
            );
            if is_mod {
                Self::draw_modified_accent(bmp, vy, card_h, scale);
            }
            tr.draw_inline_text(
                bmp,
                title,
                (12.0 * scale).round() as i32,
                ((vy + 7.0) * scale).round() as i32,
                (10.0 * scale).round() as i32,
                ((track_x0 - 8.0) * scale).round() as i32,
                11.6 * scale,
                15.0 * scale,
                (238, 246, 255),
            );
            tr.draw_inline_text(
                bmp,
                subtitle,
                (12.0 * scale).round() as i32,
                ((vy + 24.5) * scale).round() as i32,
                (10.0 * scale).round() as i32,
                ((track_x0 - 8.0) * scale).round() as i32,
                9.6 * scale,
                13.0 * scale,
                (142, 168, 212),
            );

            // Track background & filled bar
            let cy = vy + 23.0;
            bmp.draw_aa_rounded_box(
                (
                    track_x0 * scale,
                    (cy - 3.0) * scale,
                    track_x1 * scale,
                    (cy + 3.0) * scale,
                ),
                3.0 * scale,
                [42, 58, 96, 235],
                [35, 48, 82, 235],
                0.0,
                [0, 0, 0, 0],
                [0, 0, 0, 0],
                0.0,
                0.0,
                [0, 0, 0, 0],
                0,
            );
            let frac = kind.fraction_of(value);
            let knob_x = track_x0 + (track_x1 - track_x0) * frac;
            if knob_x > track_x0 + 3.0 {
                bmp.draw_aa_rounded_box(
                    (
                        track_x0 * scale,
                        (cy - 3.0) * scale,
                        knob_x * scale,
                        (cy + 3.0) * scale,
                    ),
                    3.0 * scale,
                    [96, 165, 250, 250],
                    [37, 99, 235, 250],
                    0.0,
                    [0, 0, 0, 0],
                    [0, 0, 0, 0],
                    0.0,
                    0.0,
                    [0, 0, 0, 0],
                    0,
                );
            }
            bmp.draw_aa_circle(
                knob_x * scale,
                cy * scale,
                7.2 * scale,
                [235, 246, 255, 255],
                [96, 165, 250, 255],
            );

            // Value readout badge
            let bx0 = track_x1 + 10.0;
            let bx1 = right_edge - 8.0;
            bmp.draw_aa_rounded_box(
                (
                    bx0 * scale,
                    (vy + 11.0) * scale,
                    bx1 * scale,
                    (vy + 35.0) * scale,
                ),
                6.0 * scale,
                [30, 48, 86, 235],
                [24, 38, 70, 235],
                0.8 * scale,
                [88, 138, 220, 155],
                [88, 138, 220, 155],
                0.0,
                0.0,
                [0, 0, 0, 0],
                0,
            );
            let vw = tr.measure_inline_width(value_text, 11.4 * scale) / scale;
            let vx = bx0 + (((bx1 - bx0) - vw) * 0.5).max(3.0);
            tr.draw_inline_text(
                bmp,
                value_text,
                (vx * scale).round() as i32,
                ((vy + 16.0) * scale).round() as i32,
                ((bx0 + 2.0) * scale).round() as i32,
                ((bx1 - 2.0) * scale).round() as i32,
                11.4 * scale,
                15.0 * scale,
                (186, 224, 255),
            );
            hits.push(SettingsHitTarget {
                key: key.to_string(),
                rect: (
                    (track_x0 - 8.0) as f64,
                    (vy + 4.0) as f64,
                    (track_x1 + 8.0) as f64,
                    (vy + card_h - 4.0) as f64,
                ),
                kind: SettingsHitKind::Slider {
                    kind,
                    track_x0: track_x0 as f64,
                    track_x1: track_x1 as f64,
                },
            });
        }
        y + card_h + 6.0
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_toggle_row(
        &self,
        bmp: &mut RgbaBitmap,
        tr: &mut TextRenderer,
        scale: f32,
        y: f32,
        right_edge: f32,
        key: &'static str,
        label: &str,
        checked: bool,
        action: SettingsAction,
        hits: &mut Vec<SettingsHitTarget>,
    ) -> f32 {
        let card_h = 34.0_f32;
        let vy = y - self.scroll_px;
        let vp_h = (bmp.height as f32) / scale;
        if vy + card_h > 0.0 && vy < vp_h {
            let hov = self.hovered_key.as_deref() == Some(key);
            let is_mod = self.is_row_modified(key);
            let (fill_a, fill_b, brd) = if hov {
                ([34, 52, 92, 232], [26, 40, 74, 232], [116, 178, 250, 200])
            } else if is_mod {
                ([24, 35, 64, 225], [18, 28, 52, 232], [245, 158, 11, 160])
            } else {
                ([24, 35, 64, 225], [18, 28, 52, 232], [70, 110, 185, 110])
            };
            bmp.draw_aa_rounded_box(
                (
                    2.0 * scale,
                    vy * scale,
                    right_edge * scale,
                    (vy + card_h) * scale,
                ),
                8.0 * scale,
                fill_a,
                fill_b,
                1.0 * scale,
                brd,
                brd,
                0.0,
                0.0,
                [0, 0, 0, 0],
                0,
            );
            if is_mod {
                Self::draw_modified_accent(bmp, vy, card_h, scale);
            }
            let sw_x1 = right_edge - 10.0;
            let sw_x0 = sw_x1 - 44.0;
            let sw_y0 = vy + 7.0;
            let sw_y1 = vy + card_h - 7.0;
            tr.draw_inline_text(
                bmp,
                label,
                (12.0 * scale).round() as i32,
                ((vy + 9.5) * scale).round() as i32,
                (10.0 * scale).round() as i32,
                ((sw_x0 - 10.0) * scale).round() as i32,
                11.8 * scale,
                15.0 * scale,
                (238, 245, 255),
            );
            let (sw_a, sw_b) = if checked {
                ([59, 130, 246, 250], [37, 99, 235, 250])
            } else {
                ([52, 65, 92, 235], [42, 52, 76, 235])
            };
            bmp.draw_aa_rounded_box(
                (sw_x0 * scale, sw_y0 * scale, sw_x1 * scale, sw_y1 * scale),
                10.0 * scale,
                sw_a,
                sw_b,
                0.8 * scale,
                [130, 180, 245, if checked { 190 } else { 70 }],
                [130, 180, 245, if checked { 190 } else { 70 }],
                0.0,
                0.0,
                [0, 0, 0, 0],
                0,
            );
            let knob_x = if checked { sw_x1 - 10.0 } else { sw_x0 + 10.0 };
            bmp.draw_aa_circle(
                knob_x * scale,
                ((sw_y0 + sw_y1) * 0.5) * scale,
                7.2 * scale,
                [255, 255, 255, 255],
                [215, 232, 255, 255],
            );
            hits.push(SettingsHitTarget {
                key: key.to_string(),
                rect: (2.0, vy as f64, right_edge as f64, (vy + card_h) as f64),
                kind: SettingsHitKind::Action(action),
            });
        }
        y + card_h + 6.0
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_cycle_row(
        &self,
        bmp: &mut RgbaBitmap,
        tr: &mut TextRenderer,
        scale: f32,
        y: f32,
        right_edge: f32,
        key: &'static str,
        label: &str,
        value: &str,
        prev_act: SettingsAction,
        next_act: SettingsAction,
        hits: &mut Vec<SettingsHitTarget>,
    ) -> f32 {
        let card_h = 36.0_f32;
        let vy = y - self.scroll_px;
        let vp_h = (bmp.height as f32) / scale;
        if vy + card_h > 0.0 && vy < vp_h {
            let is_mod = self.is_row_modified(key);
            let cyc_brd = if is_mod {
                [245, 158, 11, 160]
            } else {
                [70, 110, 185, 110]
            };
            bmp.draw_aa_rounded_box(
                (
                    2.0 * scale,
                    vy * scale,
                    right_edge * scale,
                    (vy + card_h) * scale,
                ),
                8.0 * scale,
                [24, 35, 64, 225],
                [18, 28, 52, 232],
                1.0 * scale,
                cyc_brd,
                cyc_brd,
                0.0,
                0.0,
                [0, 0, 0, 0],
                0,
            );
            if is_mod {
                Self::draw_modified_accent(bmp, vy, card_h, scale);
            }
            let prev_rect = (176.0_f32, vy + 5.0, 202.0_f32, vy + card_h - 5.0);
            let next_rect = (right_edge - 34.0, vy + 5.0, right_edge - 8.0, vy + card_h - 5.0);
            let val_x0 = prev_rect.2 + 6.0;
            let val_x1 = next_rect.0 - 6.0;

            tr.draw_inline_text(
                bmp,
                label,
                (12.0 * scale).round() as i32,
                ((vy + 10.5) * scale).round() as i32,
                (10.0 * scale).round() as i32,
                ((prev_rect.0 - 6.0) * scale).round() as i32,
                11.6 * scale,
                15.0 * scale,
                (236, 244, 255),
            );

            let prev_key: &'static str = match key {
                "cyc_shell" => "cyc_shell_prev",
                "cyc_balloon" => "cyc_balloon_prev",
                "cyc_ui_lang" => "cyc_ui_lang_prev",
                "cyc_pomodoro_preset" => "cyc_pomodoro_preset_prev",
                "cyc_power_save" => "cyc_power_save_prev",
                "cyc_tts_engine" => "cyc_tts_engine_prev",
                "cyc_sakura_voice" => "cyc_sakura_voice_prev",
                "cyc_kero_voice" => "cyc_kero_voice_prev",
                "cyc_kero_arch" => "cyc_kero_arch_prev",
                "cyc_kindle_tts_engine" => "cyc_kindle_tts_engine_prev",
                "cyc_kindle_voice" => "cyc_kindle_voice_prev",
                "cyc_provider" => "cyc_provider_prev",
                _ => "cyc_autotalk_prev",
            };
            let next_key: &'static str = match key {
                "cyc_shell" => "cyc_shell_next",
                "cyc_balloon" => "cyc_balloon_next",
                "cyc_ui_lang" => "cyc_ui_lang_next",
                "cyc_pomodoro_preset" => "cyc_pomodoro_preset_next",
                "cyc_power_save" => "cyc_power_save_next",
                "cyc_tts_engine" => "cyc_tts_engine_next",
                "cyc_sakura_voice" => "cyc_sakura_voice_next",
                "cyc_kero_voice" => "cyc_kero_voice_next",
                "cyc_kero_arch" => "cyc_kero_arch_next",
                "cyc_kindle_tts_engine" => "cyc_kindle_tts_engine_next",
                "cyc_kindle_voice" => "cyc_kindle_voice_next",
                "cyc_provider" => "cyc_provider_next",
                _ => "cyc_autotalk_next",
            };

            for (btn_key, br, arrow, act) in [
                (prev_key, prev_rect, "◀", prev_act),
                (next_key, next_rect, "▶", next_act),
            ] {
                let hov = self.hovered_key.as_deref() == Some(btn_key);
                let (ba, bb, bbrd) = if hov {
                    ([62, 108, 212, 235], [40, 80, 180, 235], [147, 197, 253, 210])
                } else {
                    ([32, 48, 86, 235], [24, 38, 70, 235], [88, 138, 220, 150])
                };
                bmp.draw_aa_rounded_box(
                    (br.0 * scale, br.1 * scale, br.2 * scale, br.3 * scale),
                    6.0 * scale,
                    ba,
                    bb,
                    0.9 * scale,
                    bbrd,
                    bbrd,
                    0.0,
                    0.0,
                    [0, 0, 0, 0],
                    0,
                );
                let aw = tr.measure_inline_width(arrow, 10.8 * scale) / scale;
                let ax = br.0 + ((br.2 - br.0 - aw) * 0.5).max(2.0);
                tr.draw_inline_text(
                    bmp,
                    arrow,
                    (ax * scale).round() as i32,
                    ((br.1 + 6.0) * scale).round() as i32,
                    ((br.0 + 1.0) * scale).round() as i32,
                    ((br.2 - 1.0) * scale).round() as i32,
                    10.8 * scale,
                    14.0 * scale,
                    (236, 245, 255),
                );
                hits.push(SettingsHitTarget {
                    key: btn_key.to_string(),
                    rect: (br.0 as f64, br.1 as f64, br.2 as f64, br.3 as f64),
                    kind: SettingsHitKind::Action(act),
                });
            }

            bmp.draw_aa_rounded_box(
                (
                    val_x0 * scale,
                    (vy + 5.0) * scale,
                    val_x1 * scale,
                    (vy + card_h - 5.0) * scale,
                ),
                6.0 * scale,
                [14, 22, 42, 235],
                [12, 18, 36, 235],
                0.8 * scale,
                [72, 112, 182, 130],
                [72, 112, 182, 130],
                0.0,
                0.0,
                [0, 0, 0, 0],
                0,
            );
            tr.draw_inline_text(
                bmp,
                value,
                ((val_x0 + 8.0) * scale).round() as i32,
                ((vy + 10.5) * scale).round() as i32,
                ((val_x0 + 6.0) * scale).round() as i32,
                ((val_x1 - 6.0) * scale).round() as i32,
                11.3 * scale,
                14.5 * scale,
                (198, 228, 255),
            );
        }
        y + card_h + 6.0
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_action_button_row(
        &self,
        bmp: &mut RgbaBitmap,
        tr: &mut TextRenderer,
        scale: f32,
        y: f32,
        right_edge: f32,
        key: &'static str,
        label: &str,
        action: SettingsAction,
        hits: &mut Vec<SettingsHitTarget>,
    ) -> f32 {
        let card_h = 36.0_f32;
        let vy = y - self.scroll_px;
        let vp_h = (bmp.height as f32) / scale;
        if vy + card_h > 0.0 && vy < vp_h {
            let hov = self.hovered_key.as_deref() == Some(key);
            let (ba, bb, brd) = if hov {
                ([56, 102, 204, 238], [38, 76, 168, 238], [147, 197, 253, 210])
            } else {
                ([30, 46, 84, 230], [22, 34, 66, 230], [88, 138, 220, 150])
            };
            bmp.draw_aa_rounded_box(
                (2.0 * scale, vy * scale, right_edge * scale, (vy + card_h) * scale),
                8.0 * scale,
                ba,
                bb,
                1.0 * scale,
                brd,
                brd,
                0.0,
                0.0,
                [0, 0, 0, 0],
                0,
            );
            let tw = tr.measure_inline_width(label, 11.6 * scale) / scale;
            let tx = 2.0 + (((right_edge - 2.0) - tw) * 0.5).max(8.0);
            tr.draw_inline_text(
                bmp,
                label,
                (tx * scale).round() as i32,
                ((vy + 10.5) * scale).round() as i32,
                (8.0 * scale).round() as i32,
                ((right_edge - 8.0) * scale).round() as i32,
                11.6 * scale,
                15.0 * scale,
                (236, 246, 255),
            );
            hits.push(SettingsHitTarget {
                key: key.to_string(),
                rect: (2.0, vy as f64, right_edge as f64, (vy + card_h) as f64),
                kind: SettingsHitKind::Action(action),
            });
        }
        y + card_h + 6.0
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_dual_action_row(
        &self,
        bmp: &mut RgbaBitmap,
        tr: &mut TextRenderer,
        scale: f32,
        y: f32,
        right_edge: f32,
        key_l: &'static str,
        label_l: &str,
        act_l: SettingsAction,
        key_r: &'static str,
        label_r: &str,
        act_r: SettingsAction,
        hits: &mut Vec<SettingsHitTarget>,
    ) -> f32 {
        let card_h = 36.0_f32;
        let vy = y - self.scroll_px;
        let vp_h = (bmp.height as f32) / scale;
        if vy + card_h > 0.0 && vy < vp_h {
            let gap = 8.0_f32;
            let half = (right_edge - 2.0 - gap) * 0.5;
            for (k, lbl, act, x0, x1) in [
                (key_l, label_l, act_l, 2.0, 2.0 + half),
                (key_r, label_r, act_r, 2.0 + half + gap, right_edge),
            ] {
                let hov = self.hovered_key.as_deref() == Some(k);
                let (ba, bb, brd) = if hov {
                    ([56, 102, 204, 238], [38, 76, 168, 238], [147, 197, 253, 210])
                } else {
                    ([30, 46, 84, 230], [22, 34, 66, 230], [88, 138, 220, 150])
                };
                bmp.draw_aa_rounded_box(
                    (x0 * scale, vy * scale, x1 * scale, (vy + card_h) * scale),
                    8.0 * scale,
                    ba,
                    bb,
                    1.0 * scale,
                    brd,
                    brd,
                    0.0,
                    0.0,
                    [0, 0, 0, 0],
                    0,
                );
                let tw = tr.measure_inline_width(lbl, 11.4 * scale) / scale;
                let tx = x0 + (((x1 - x0) - tw) * 0.5).max(6.0);
                tr.draw_inline_text(
                    bmp,
                    lbl,
                    (tx * scale).round() as i32,
                    ((vy + 10.5) * scale).round() as i32,
                    ((x0 + 4.0) * scale).round() as i32,
                    ((x1 - 4.0) * scale).round() as i32,
                    11.4 * scale,
                    15.0 * scale,
                    (236, 246, 255),
                );
                hits.push(SettingsHitTarget {
                    key: k.to_string(),
                    rect: (x0 as f64, vy as f64, x1 as f64, (vy + card_h) as f64),
                    kind: SettingsHitKind::Action(act),
                });
            }
        }
        y + card_h + 6.0
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_model_action_row(
        &self,
        bmp: &mut RgbaBitmap,
        tr: &mut TextRenderer,
        scale: f32,
        y: f32,
        right_edge: f32,
        key: String,
        label: &str,
        btn_label: &str,
        danger: bool,
        action: Option<SettingsAction>,
        hits: &mut Vec<SettingsHitTarget>,
    ) -> f32 {
        let card_h = 34.0_f32;
        let vy = y - self.scroll_px;
        let vp_h = (bmp.height as f32) / scale;
        if vy + card_h > 0.0 && vy < vp_h {
            bmp.draw_aa_rounded_box(
                (2.0 * scale, vy * scale, right_edge * scale, (vy + card_h) * scale),
                8.0 * scale,
                [24, 35, 64, 220],
                [18, 28, 52, 228],
                1.0 * scale,
                [70, 110, 185, 105],
                [70, 110, 185, 105],
                0.0,
                0.0,
                [0, 0, 0, 0],
                0,
            );
            let bx1 = right_edge - 8.0;
            let bx0 = bx1 - 74.0;
            let by0 = vy + 5.0;
            let by1 = vy + card_h - 5.0;
            tr.draw_inline_text(
                bmp,
                label,
                (12.0 * scale).round() as i32,
                ((vy + 9.5) * scale).round() as i32,
                (10.0 * scale).round() as i32,
                ((bx0 - 8.0) * scale).round() as i32,
                11.4 * scale,
                15.0 * scale,
                (234, 244, 255),
            );
            let hov = action.is_some() && self.hovered_key.as_deref() == Some(key.as_str());
            let (ba, bb, bbrd, txt_rgb) = if action.is_none() {
                ([36, 48, 76, 180], [28, 38, 62, 180], [90, 118, 165, 110], (164, 188, 224))
            } else if danger {
                if hov {
                    ([220, 56, 68, 240], [180, 38, 50, 240], [252, 165, 165, 220], (255, 255, 255))
                } else {
                    ([138, 38, 52, 225], [108, 28, 42, 225], [220, 96, 108, 165], (254, 215, 215))
                }
            } else if hov {
                ([56, 118, 232, 240], [37, 86, 198, 240], [147, 197, 253, 220], (255, 255, 255))
            } else {
                ([36, 74, 152, 225], [26, 56, 122, 225], [106, 162, 242, 165], (224, 240, 255))
            };
            bmp.draw_aa_rounded_box(
                (bx0 * scale, by0 * scale, bx1 * scale, by1 * scale),
                6.0 * scale,
                ba,
                bb,
                0.9 * scale,
                bbrd,
                bbrd,
                0.0,
                0.0,
                [0, 0, 0, 0],
                0,
            );
            let tw = tr.measure_inline_width(btn_label, 10.8 * scale) / scale;
            let tx = bx0 + (((bx1 - bx0) - tw) * 0.5).max(4.0);
            tr.draw_inline_text(
                bmp,
                btn_label,
                (tx * scale).round() as i32,
                ((by0 + 5.5) * scale).round() as i32,
                ((bx0 + 2.0) * scale).round() as i32,
                ((bx1 - 2.0) * scale).round() as i32,
                10.8 * scale,
                14.0 * scale,
                txt_rgb,
            );
            if let Some(act) = action {
                hits.push(SettingsHitTarget {
                    key,
                    rect: (bx0 as f64, by0 as f64, bx1 as f64, by1 as f64),
                    kind: SettingsHitKind::Action(act),
                });
            }
        }
        y + card_h + 6.0
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_info_row(
        &self,
        bmp: &mut RgbaBitmap,
        tr: &mut TextRenderer,
        scale: f32,
        y: f32,
        right_edge: f32,
        label: &str,
        value: &str,
    ) -> f32 {
        let card_h = 30.0_f32;
        let vy = y - self.scroll_px;
        let vp_h = (bmp.height as f32) / scale;
        if vy + card_h > 0.0 && vy < vp_h {
            bmp.draw_aa_rounded_box(
                (2.0 * scale, vy * scale, right_edge * scale, (vy + card_h) * scale),
                7.0 * scale,
                [16, 25, 46, 215],
                [13, 20, 38, 220],
                0.8 * scale,
                [64, 96, 158, 95],
                [64, 96, 158, 95],
                0.0,
                0.0,
                [0, 0, 0, 0],
                0,
            );
            tr.draw_inline_text(
                bmp,
                label,
                (12.0 * scale).round() as i32,
                ((vy + 8.0) * scale).round() as i32,
                (10.0 * scale).round() as i32,
                (116.0 * scale).round() as i32,
                10.8 * scale,
                14.0 * scale,
                (148, 178, 224),
            );
            tr.draw_inline_text(
                bmp,
                value,
                (122.0 * scale).round() as i32,
                ((vy + 8.0) * scale).round() as i32,
                (120.0 * scale).round() as i32,
                ((right_edge - 8.0) * scale).round() as i32,
                10.8 * scale,
                14.0 * scale,
                (214, 232, 255),
            );
        }
        y + card_h + 6.0
    }
}

fn format_routing_model_label(
    lang: UiLang,
    value: &str,
    auto_label: &str,
    is_router: bool,
) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("off") {
        if is_router {
            return "OFF".to_string();
        }
        return match lang {
            UiLang::Ko => "메인 모델 유지".to_string(),
            UiLang::En => "Use Main Model".to_string(),
            UiLang::Ja => "メインモデル維持".to_string(),
        };
    }
    if trimmed.eq_ignore_ascii_case("self") {
        return match lang {
            UiLang::Ko => "Self (e4b 자가 승격)".to_string(),
            UiLang::En => "Self (e4b Auto-Escalate)".to_string(),
            UiLang::Ja => "Self (e4b 自律昇格)".to_string(),
        };
    }
    if trimmed.eq_ignore_ascii_case("auto") {
        return auto_label.to_string();
    }
    trimmed.to_string()
}

fn format_cloud_fallback_label(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "" | "off" => "OFF".to_string(),
        "gemini-paid" => "Gemini CLI (agy)".to_string(),
        "gemini-api" => "Gemini API".to_string(),
        "claude" => "Claude (API/CLI)".to_string(),
        "chatgpt-free" => "ChatGPT / Codex".to_string(),
        "openai-compatible" => "OpenAI Compat".to_string(),
        other => other.to_string(),
    }
}
