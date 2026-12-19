//! A second native viewport sharing the main application's edit timer,
//! opacity and focus filtering, with independent persisted geometry.

use crate::hotkey::{local_shortcut_pressed, HotkeyConfig};
use crate::outgoing::{OutgoingMonitor, NEUT_SLOTS, SHOT_SLOTS};
use eframe::egui::{self, Color32};
use eve_log_parser::locale::HitQuality;
use std::time::{Duration, Instant};

pub const MIN_OUTGOING_SIZE: [f32; 2] = [96.0, 24.0];
pub const DEFAULT_OUTGOING_SIZE: [f32; 2] = [164.0, 44.0];

/// The presentation palette has no effect on the recorded combat history.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HitPalette {
    #[default]
    Rarity,
    Red,
    Green,
    Blue,
    Amber,
    Grayscale,
}

const HIT_QUALITIES: [HitQuality; 7] = [
    HitQuality::Miss, HitQuality::Grazes, HitQuality::Glances,
    HitQuality::Hits, HitQuality::Penetrates, HitQuality::Smashes, HitQuality::Wrecking,
];

impl HitPalette {
    pub const ALL: [Self; 6] = [
        Self::Rarity, Self::Red, Self::Green, Self::Blue, Self::Amber, Self::Grayscale,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Rarity => "Rarity",
            Self::Red => "Red",
            Self::Green => "Green",
            Self::Blue => "Blue",
            Self::Amber => "Amber",
            Self::Grayscale => "Grayscale",
        }
    }

    fn rgb(self) -> [(u8, u8, u8); 7] {
        // Each gradient gets progressively lighter from Miss to Wrecking.
        // The intermediate shades stay distinct even on very small dots.
        match self {
            Self::Rarity => [
                (157, 157, 157), (255, 255, 255), (30, 255, 0), (0, 112, 221),
                (163, 53, 238), (255, 128, 0), (255, 215, 0),
            ],
            Self::Red => [
                (93, 26, 30), (130, 35, 40), (170, 45, 50), (208, 58, 60),
                (242, 82, 77), (255, 126, 118), (255, 190, 182),
            ],
            Self::Green => [
                (21, 69, 34), (25, 100, 43), (30, 137, 55), (40, 174, 66),
                (58, 214, 82), (107, 241, 130), (184, 255, 195),
            ],
            Self::Blue => [
                (27, 47, 105), (32, 69, 144), (40, 95, 188), (49, 126, 225),
                (73, 159, 250), (119, 195, 255), (181, 227, 255),
            ],
            Self::Amber => [
                (87, 47, 12), (124, 69, 15), (162, 94, 19), (200, 125, 23),
                (236, 159, 32), (255, 200, 79), (255, 238, 167),
            ],
            Self::Grayscale => [
                (61, 61, 61), (90, 90, 90), (121, 121, 121), (154, 154, 154),
                (188, 188, 188), (221, 221, 221), (255, 255, 255),
            ],
        }
    }

    fn color(self, quality: HitQuality) -> Color32 {
        let index = match quality {
            HitQuality::Miss => 0,
            HitQuality::Grazes => 1,
            HitQuality::Glances => 2,
            HitQuality::Hits => 3,
            HitQuality::Penetrates => 4,
            HitQuality::Smashes => 5,
            HitQuality::Wrecking => 6,
        };
        let (r, g, b) = self.rgb()[index];
        Color32::from_rgb(r, g, b)
    }

    /// The preview is always ordered by quality, not chronological direction.
    pub fn draw_preview(self, ui: &mut egui::Ui, diameter: f32) {
        let diameter = diameter.max(4.0);
        let step = diameter * 1.35;
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(diameter + step * 6.0, diameter + 2.0),
            egui::Sense::hover(),
        );
        for (i, quality) in HIT_QUALITIES.into_iter().enumerate() {
            ui.painter().circle_filled(
                egui::pos2(rect.left() + diameter * 0.5 + step * i as f32, rect.center().y),
                diameter * 0.5, self.color(quality),
            );
        }
        response.on_hover_text("Miss → Grazes → Glances off → Hits → Penetrates → Smashes → Wrecking");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct OutgoingWindowSettings {
    pub position: Option<[f32; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub windows_client_position: Option<[i32; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub macos_client_position: Option<[f32; 2]>,
    pub size: [f32; 2],
}

impl Default for OutgoingWindowSettings {
    fn default() -> Self {
        Self { position: None, windows_client_position: None, macos_client_position: None, size: DEFAULT_OUTGOING_SIZE }
    }
}

impl OutgoingWindowSettings {
    pub fn normalized(mut self) -> Self {
        if !self.size.iter().all(|v| v.is_finite()) { self.size = DEFAULT_OUTGOING_SIZE; }
        self.size[0] = self.size[0].clamp(MIN_OUTGOING_SIZE[0], 3000.0);
        self.size[1] = self.size[1].clamp(MIN_OUTGOING_SIZE[1], 1000.0);
        self.position = self.position.filter(|p| p.iter().all(|v| v.is_finite()));
        self.macos_client_position = self.macos_client_position.filter(|p| p.iter().all(|v| v.is_finite()));
        self
    }
}

#[derive(Clone, Copy)]
pub struct WindowAppearance {
    pub editing: bool,
    pub always_on_top: bool,
    pub passthrough: bool,
    pub alpha: u8,
    pub hidden: bool,
    pub hotkey: HotkeyConfig,
    pub newest_left: bool,
    pub hit_palette: HitPalette,
}

#[derive(Default)]
pub struct WindowResult {
    pub close_requested: bool,
    pub open_settings: bool,
    pub interacting: bool,
    pub geometry_changed: bool,
}

pub struct OutgoingWindow {
    settings: OutgoingWindowSettings,
    // These are fixed for the lifetime of a viewport. Reissuing a changing
    // initial-size/position builder each frame would fight the user's resize.
    initial: Option<OutgoingWindowSettings>,
    editing: Option<bool>,
    settle_until: Option<Instant>,
    #[cfg(target_os = "macos")]
    macos_anchor: crate::macos_geometry::ContentAnchor,
    #[cfg(target_os = "windows")]
    windows_window: crate::windows_window::WindowsWindow,
}

impl OutgoingWindow {
    pub fn new(settings: OutgoingWindowSettings) -> Self {
        Self {
            settings: settings.normalized(), initial: None, editing: None, settle_until: None,
            #[cfg(target_os = "macos")]
            macos_anchor: crate::macos_geometry::ContentAnchor::default(),
            #[cfg(target_os = "windows")]
            windows_window: crate::windows_window::WindowsWindow::default(),
        }
    }

    pub fn settings(&self) -> OutgoingWindowSettings { self.settings }

    /// The native viewport is removed when disabled, and on focus loss on
    /// non-Windows platforms. Windows instead keeps the HWND cloaked.
    pub fn suspend(&mut self) {
        self.initial = None;
        self.editing = None;
        self.settle_until = None;
        #[cfg(target_os = "macos")]
        { self.macos_anchor = crate::macos_geometry::ContentAnchor::default(); }
        #[cfg(target_os = "windows")]
        self.windows_window.reset();
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        monitor: &OutgoingMonitor,
        appearance: WindowAppearance,
        title: &str,
    ) -> WindowResult {
        let now = Instant::now();
        let creating = self.initial.is_none();
        let initial = *self.initial.get_or_insert(self.settings);
        let mode_changed = self.editing.is_some_and(|editing| editing != appearance.editing);
        #[cfg(target_os = "macos")]
        {
            if creating {
                // A focus-filtered child is recreated in whichever mode is
                // currently active. Restore the same saved *content* origin.
                self.macos_anchor = crate::macos_geometry::ContentAnchor::from_saved(
                    initial.macos_client_position, now);
            } else if mode_changed {
                // The immediate viewport builder can apply decorations
                // before invoking the callback. Use its last measured inner
                // position, captured on the preceding frame.
                self.macos_anchor.begin(None, now);
            }
        }
        #[cfg(target_os = "windows")]
        if mode_changed {
            // Capture before the immediate viewport builder applies changes.
            self.windows_window.begin_transition(None);
        }
        self.editing = Some(appearance.editing);
        if creating || mode_changed {
            self.settle_until = Some(now + Duration::from_millis(350));
        }
        let level = if !appearance.editing || appearance.always_on_top {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        };
        let mut builder = egui::ViewportBuilder::default()
            .with_title(title)
            .with_app_id("eve-weapon-intel")
            .with_inner_size(initial.size)
            .with_min_inner_size(MIN_OUTGOING_SIZE)
            .with_transparent(true)
            .with_active(false)
            .with_decorations(appearance.editing)
            .with_resizable(appearance.editing)
            .with_window_level(level)
            .with_mouse_passthrough(appearance.passthrough);
        if !cfg!(target_os = "windows") || initial.windows_client_position.is_none() {
            let position = initial.position;
            #[cfg(target_os = "macos")]
            let position = initial.macos_client_position.or(position);
            if let Some([x, y]) = position {
                builder = builder.with_position(egui::pos2(x, y));
            }
        }

        let mut result = WindowResult::default();
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("outgoing-combat-panel"),
            builder,
            |child_ctx, class| {
                if class == egui::ViewportClass::Embedded {
                    if appearance.hidden { return; }
                    // Native eframe supports independent viewports; this
                    // fallback is only for a backend that embeds them.
                    let mut open = true;
                    egui::Window::new(title).open(&mut open)
                        .default_size(egui::vec2(initial.size[0], initial.size[1]))
                        .show(child_ctx, |ui| draw_indicators(ui, monitor, appearance.editing, appearance.newest_left, appearance.hit_palette));
                    result.close_requested = !open;
                    return;
                }
                result.close_requested = child_ctx.input(|input| input.viewport().close_requested());
                if result.close_requested { return; }

                #[cfg(target_os = "windows")]
                if let Some(hwnd) = crate::windows_window::child_handle(title) {
                    if self.windows_window.refresh(hwnd, self.settings.windows_client_position,
                        self.settings.position.is_none(), None, true) {
                        self.settle_until = Some(Instant::now() + Duration::from_millis(350));
                    }
                    self.windows_window.set_hidden(appearance.hidden);
                }

                #[cfg(not(target_os = "windows"))]
                if mode_changed {
                    // Some native platforms change client geometry when the
                    // title bar is added or removed. Keep the chosen size
                    // and (on macOS) the client origin, without stealing focus.
                    child_ctx.send_viewport_cmd(egui::ViewportCommand::Resizable(true));
                    child_ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(
                        egui::vec2(self.settings.size[0], self.settings.size[1])
                    ));
                    #[cfg(not(target_os = "macos"))]
                    if let Some([x, y]) = self.settings.position {
                        child_ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, y)));
                    }
                    child_ctx.send_viewport_cmd(egui::ViewportCommand::Resizable(appearance.editing));
                    #[cfg(target_os = "macos")]
                    self.macos_anchor.place_for_mode(child_ctx, appearance.editing);
                }
                result.interacting = appearance.editing && child_ctx.input(|input| input.pointer.any_down());
                result.open_settings = !appearance.editing && child_ctx.input(|input| {
                    input.pointer.button_double_clicked(egui::PointerButton::Primary)
                        || input.events.iter().any(|event| local_shortcut_pressed(event, appearance.hotkey))
                });

                #[cfg(target_os = "macos")]
                let placing = if mode_changed {
                    // The queued native commands have not all run yet.
                    child_ctx.request_repaint_after(Duration::from_millis(16));
                    true
                } else if child_ctx.input(|input| input.viewport().minimized == Some(true)) {
                    true
                } else {
                    self.macos_anchor.update(child_ctx, appearance.editing)
                };
                #[cfg(not(target_os = "macos"))]
                let placing = false;
                if !placing && !self.settle_until.is_some_and(|until| now < until) {
                    self.settle_until = None;
                    #[cfg(target_os = "windows")]
                    let needs_native_position = !self.windows_window.is_minimized()
                        && self.windows_window.origin().is_some_and(|p| Some(p) != self.settings.windows_client_position);
                    #[cfg(not(target_os = "windows"))]
                    let needs_native_position = false;
                    #[cfg(target_os = "windows")]
                    let minimized = self.windows_window.is_minimized();
                    #[cfg(not(target_os = "windows"))]
                    let minimized = false;
                    #[cfg(target_os = "macos")]
                    let needs_macos_position = position_changed(
                        self.settings.macos_client_position,
                        child_ctx.input(|input| input.viewport().inner_rect.map(|r| [r.min.x, r.min.y]))
                            .filter(|p| p.iter().all(|v| v.is_finite())),
                    );
                    #[cfg(not(target_os = "macos"))]
                    let needs_macos_position = false;
                    if !minimized && (appearance.editing || self.settings.position.is_none()
                        || needs_native_position || needs_macos_position) {
                        let (outer, inner) = child_ctx.input(|input| (
                            input.viewport().outer_rect, input.viewport().inner_rect
                        ));
                        let rect = inner.unwrap_or_else(|| child_ctx.screen_rect());
                        let size = [rect.width(), rect.height()];
                        let position = outer.map(|r| [r.min.x, r.min.y])
                            .filter(|p| p.iter().all(|v| v.is_finite()))
                            .or(self.settings.position);
                        if size.iter().all(|v| v.is_finite() && *v > 0.0) {
                            let windows_client_position = self.settings.windows_client_position;
                            #[cfg(target_os = "windows")]
                            let windows_client_position = self.windows_window.origin().or(windows_client_position);
                            let macos_client_position = self.settings.macos_client_position;
                            #[cfg(target_os = "macos")]
                            let macos_client_position = inner.map(|r| [r.min.x, r.min.y])
                                .filter(|p| p.iter().all(|v| v.is_finite()))
                                .or(macos_client_position);
                            let new = OutgoingWindowSettings { size, position, windows_client_position, macos_client_position }.normalized();
                            if geometry_changed(self.settings, new) {
                                self.settings = new;
                                result.geometry_changed = true;
                            }
                        }
                    }
                }

                egui::CentralPanel::default()
                    .frame(egui::Frame::default()
                        .fill(Color32::from_rgba_unmultiplied(3, 3, 5, appearance.alpha))
                        .inner_margin(egui::Margin::same(0)))
                    .show(child_ctx, |ui| {
                        if !appearance.hidden {
                            draw_indicators(ui, monitor, appearance.editing, appearance.newest_left, appearance.hit_palette);
                        }
                    });
            },
        );
        result
    }
}

fn geometry_changed(a: OutgoingWindowSettings, b: OutgoingWindowSettings) -> bool {
    let moves = if cfg!(target_os = "macos") && b.macos_client_position.is_some() {
        // Outer coordinates legitimately differ between edit and overlay.
        // Persist only actual content movement (or first migration).
        position_changed(a.macos_client_position, b.macos_client_position)
    } else {
        position_changed(a.position, b.position)
    };
    let native_moves = match (a.windows_client_position, b.windows_client_position) {
        (Some(a), Some(b)) => a != b,
        (None, Some(_)) => true,
        _ => false,
    };
    moves || native_moves || (a.size[0] - b.size[0]).abs() >= 1.0 || (a.size[1] - b.size[1]).abs() >= 1.0
}

fn position_changed(a: Option<[f32; 2]>, b: Option<[f32; 2]>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => (a[0] - b[0]).abs() >= 1.0 || (a[1] - b[1]).abs() >= 1.0,
        (None, Some(_)) => true,
        _ => false,
    }
}

fn quality_label(quality: HitQuality) -> &'static str {
    match quality {
        HitQuality::Miss => "Miss",
        HitQuality::Grazes => "Grazes",
        HitQuality::Glances => "Glances off",
        HitQuality::Hits => "Hits",
        HitQuality::Penetrates => "Penetrates",
        HitQuality::Smashes => "Smashes",
        HitQuality::Wrecking => "Wrecking",
    }
}

fn amount_label(amount: f64) -> String {
    amount.to_string()
}

fn draw_indicators(
    ui: &mut egui::Ui, monitor: &OutgoingMonitor, interactive: bool,
    newest_left: bool, hit_palette: HitPalette,
) {
    let rect = ui.available_rect_before_wrap().shrink(2.0);
    if rect.width() <= 0.0 || rect.height() <= 0.0 { return; }
    let painter = ui.painter().clone();
    let row_height = rect.height() * 0.5;
    let shot_width = rect.width() / SHOT_SLOTS as f32;
    let radius = (shot_width * 0.34).min(row_height * 0.35).min(16.0).max(0.7);
    for (i, shot) in monitor.shot_slots(newest_left).iter().enumerate() {
        let center = egui::pos2(rect.left() + shot_width * (i as f32 + 0.5),
            rect.top() + row_height * 0.5);
        let hint = if let Some(quality) = shot {
            painter.circle_filled(center, radius, hit_palette.color(*quality));
            quality_label(*quality)
        } else {
            // A real miss is a filled dot in the selected palette. An unused slot is a
            // muted hollow ring, so it cannot be confused with a miss.
            painter.circle_stroke(center, radius, egui::Stroke::new(0.75_f32, Color32::from_gray(93)));
            "No recent turret shot"
        };
        if interactive {
            ui.interact(egui::Rect::from_center_size(center, egui::vec2(shot_width, row_height)),
                ui.id().with(("outgoing-shot", i)), egui::Sense::hover()).on_hover_text(hint);
        }
    }

    let number_width = rect.width() / NEUT_SLOTS as f32;
    for (i, amount) in monitor.neut_slots(newest_left).iter().enumerate() {
        let center = egui::pos2(rect.left() + number_width * (i as f32 + 0.5),
            rect.top() + row_height * 1.5);
        let (label, color) = match amount {
            Some(amount) => (amount_label(*amount), Color32::from_rgb(211, 231, 244)),
            None => ("–".to_owned(), Color32::from_gray(105)),
        };
        let font_size = (row_height * 0.83).min(18.0).max(4.0);
        let mut font = egui::FontId::proportional(font_size);
        let width = painter.layout_no_wrap(label.clone(), font.clone(), color).size().x;
        if width > number_width - 1.0 && width > 0.0 {
            font.size = (font_size * (number_width - 1.0).max(1.0) / width).max(3.0);
        }
        painter.text(center, egui::Align2::CENTER_CENTER, &label, font, color);
        if interactive {
            ui.interact(egui::Rect::from_center_size(center, egui::vec2(number_width, row_height)),
                ui.id().with(("outgoing-neut", i)), egui::Sense::hover()).on_hover_text(
                amount.map(|amount| format!("{} GJ neutralized", amount_label(amount)))
                    .unwrap_or_else(|| "No recent outgoing neutralization".to_owned()));
        }
    }
    ui.allocate_rect(rect, egui::Sense::hover());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn small_window_geometry_round_trip_and_restore() {
        let settings = OutgoingWindowSettings {
            position: Some([320.0, 20.0]), windows_client_position: None,
            macos_client_position: None, size: [80.0, 15.0],
        }.normalized();
        assert_eq!(settings.size, MIN_OUTGOING_SIZE);
        let mut window = OutgoingWindow::new(settings);
        window.suspend();
        assert_eq!(window.settings(), settings);
        assert!(geometry_changed(settings, OutgoingWindowSettings { size: [100.0, 30.0], ..settings }));
        let restored: OutgoingWindowSettings = serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(restored, settings);
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_decoration_shift_is_not_a_user_move() {
        let settings = OutgoingWindowSettings {
            position: Some([-400.0, 100.0]),
            macos_client_position: Some([-400.0, 128.0]),
            ..OutgoingWindowSettings::default()
        };
        let borderless = OutgoingWindowSettings {
            position: settings.macos_client_position,
            ..settings
        };
        assert!(!geometry_changed(settings, borderless));
        let moved = OutgoingWindowSettings {
            position: Some([-300.0, 128.0]),
            macos_client_position: Some([-300.0, 128.0]),
            ..borderless
        };
        assert!(geometry_changed(borderless, moved));
        let legacy = OutgoingWindowSettings { macos_client_position: None, ..settings };
        assert!(geometry_changed(legacy, settings));
    }

    #[test]
    fn seven_distinct_rarity_colors_in_hit_quality_order() {
        let qualities = [HitQuality::Miss, HitQuality::Grazes, HitQuality::Glances,
            HitQuality::Hits, HitQuality::Penetrates, HitQuality::Smashes, HitQuality::Wrecking];
        let expected = [(157,157,157), (255,255,255), (30,255,0), (0,112,221),
            (163,53,238), (255,128,0), (255,215,0)];
        for (quality, (r,g,b)) in qualities.into_iter().zip(expected) {
            assert_eq!(HitPalette::Rarity.color(quality), Color32::from_rgb(r,g,b));
        }
    }

    #[test]
    fn gradients_are_distinct_and_increase_in_luminance() {
        fn luminance((r, g, b): (u8, u8, u8)) -> f32 {
            fn linear(c: u8) -> f32 {
                let v = f32::from(c) / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            }
            0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
        }
        for palette in HitPalette::ALL {
            let colors = palette.rgb();
            for (i, quality) in HIT_QUALITIES.into_iter().enumerate() {
                let (r, g, b) = colors[i];
                assert_eq!(palette.color(quality), Color32::from_rgb(r, g, b));
                assert!(!colors[..i].contains(&colors[i]), "{palette:?}: duplicate color");
            }
            if palette != HitPalette::Rarity {
                for pair in colors.windows(2) {
                    assert!(luminance(pair[0]) < luminance(pair[1]), "{palette:?}");
                }
            }
            let json = serde_json::to_string(&palette).unwrap();
            assert_eq!(serde_json::from_str::<HitPalette>(&json).unwrap(), palette);
        }
        assert_eq!(HitPalette::default(), HitPalette::Rarity);
    }

    #[test]
    fn labels_keep_zero_and_fractional_amounts() {
        assert_eq!(amount_label(0.0), "0");
        assert_eq!(amount_label(419.0), "419");
        assert_eq!(amount_label(12.5), "12.5");
    }
}
