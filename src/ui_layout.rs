//! Compact, responsive UI sizing without changing egui's viewport zoom.

use eframe::egui;

pub const MIN_WINDOW_SIZE: [f32; 2] = [180.0, 140.0];
pub const DEFAULT_WINDOW_SIZE: [f32; 2] = [520.0, 500.0];
const REFERENCE_SIZE: [f32; 2] = [340.0, 320.0];
const MIN_UI_SCALE: f32 = 0.60;

#[derive(Clone, Copy, Debug)]
pub struct UiDensity {
    pub scale: f32,
    pub compact: bool,
}

impl UiDensity {
    pub fn from_size(size: [f32; 2]) -> Self {
        // A minimized or not-yet-created viewport may report zero or NaN.
        // Fall back to the normal density until it becomes measurable.
        if !size.iter().all(|value| value.is_finite() && *value > 0.0) {
            return Self { scale: 1.0, compact: false };
        }
        let scale = (size[0] / REFERENCE_SIZE[0])
            .min(size[1] / REFERENCE_SIZE[1])
            .clamp(MIN_UI_SCALE, 1.0);
        // Quantize to one-percent steps to avoid rebuilding fonts for
        // insignificant subpixel changes while the window is being dragged.
        Self {
            scale: (scale * 100.0).round() / 100.0,
            compact: size[0] < REFERENCE_SIZE[0],
        }
    }

    pub fn points(self, size: f32) -> f32 {
        size * self.scale
    }

    pub fn heading_size(self) -> f32 {
        self.points(14.0).max(10.0)
    }

    pub fn margin(self, points: f32) -> egui::Margin {
        egui::Margin::same(self.points(points).round() as i8)
    }
}

pub fn normalize_window_size(size: [f32; 2]) -> [f32; 2] {
    if !size.iter().all(|value| value.is_finite()) {
        return DEFAULT_WINDOW_SIZE;
    }
    [
        size[0].clamp(MIN_WINDOW_SIZE[0], 6000.0),
        size[1].clamp(MIN_WINDOW_SIZE[1], 4000.0),
    ]
}

/// Tracks an automatically enlarged settings window independently of the
/// user's preferred overlay height. Native geometry is still saved after a
/// user resize/move, but a temporary layout expansion is not a resize choice.
#[derive(Debug, Default)]
pub struct SettingsHeight {
    minimum: Option<f32>,
    temporary: Option<TemporaryHeight>,
}

#[derive(Clone, Copy, Debug)]
struct TemporaryHeight {
    original: f32,
    applied: f32,
}

#[derive(Debug, Default, PartialEq)]
pub struct SettingsHeightChange {
    pub minimum: Option<f32>,
    pub expand_to: Option<f32>,
}

impl SettingsHeight {
    pub fn adjust(&mut self, current: f32, content: f32) -> SettingsHeightChange {
        if !current.is_finite() || current <= 0.0 || !content.is_finite() {
            return SettingsHeightChange::default();
        }
        let required = content.ceil().max(MIN_WINDOW_SIZE[1]);
        let mut change = SettingsHeightChange::default();
        if self.minimum != Some(required) {
            self.minimum = Some(required);
            change.minimum = Some(required);
        }
        // Allow a pixel of native rounding; avoid repeatedly requesting the
        // same resize while a compositor is applying it (or refuses it).
        if current + 1.0 < required
            && !self.temporary.is_some_and(|temp| (temp.applied - required).abs() < 1.0)
        {
            let original = self.temporary.map_or(current, |temp| temp.original);
            self.temporary = Some(TemporaryHeight { original, applied: required });
            change.expand_to = Some(required);
        }
        change
    }

    /// Call after native resize/decorations have settled. A movement at the
    /// temporary size must not overwrite the user's saved compact height.
    pub fn logical_height(&mut self, actual: f32) -> f32 {
        if let Some(temp) = self.temporary {
            if (actual - temp.applied).abs() <= 2.0 {
                return temp.original;
            }
            // A compositor may be slow or decline the enlargement. Retain
            // the outstanding request rather than issuing it every frame.
            if (actual - temp.original).abs() <= 2.0
                && self.minimum.is_some_and(|minimum| minimum > actual + 1.0)
            {
                return actual;
            }
            // A different height is a deliberate user resize, or the native
            // window manager imposed a different size.
            self.temporary = None;
        }
        actual
    }

    /// Restore the original native minimum when returning to overlay mode.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Always derive the style from its unscaled baseline. Changing the context's
/// zoom factor instead would also change viewport points and geometry storage,
/// causing a resize/zoom feedback loop.
pub fn scaled_style(base: &egui::Style, density: UiDensity) -> egui::Style {
    let mut style = base.clone();
    if density.scale >= 1.0 {
        return style;
    }

    for font in style.text_styles.values_mut() {
        // Keep small text usable, and never enlarge a font at compact sizes.
        font.size = density.points(font.size).max(font.size.min(8.5));
    }
    if let Some(font) = &mut style.override_font_id {
        font.size = density.points(font.size).max(font.size.min(8.5));
    }

    let spacing = &mut style.spacing;
    spacing.item_spacing = spacing.item_spacing * density.scale;
    spacing.button_padding = spacing.button_padding * density.scale;
    spacing.interact_size = spacing.interact_size * density.scale;
    spacing.interact_size.y = spacing.interact_size.y.max(12.0);
    spacing.indent *= density.scale;
    spacing.slider_width *= density.scale;
    spacing.icon_width *= density.scale;
    spacing.icon_width_inner *= density.scale;
    spacing.icon_spacing *= density.scale;
    style
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_normal_sizes_remain_at_full_scale() {
        for size in [[340.0, 320.0], [520.0, 500.0], [1200.0, 800.0]] {
            let density = UiDensity::from_size(size);
            assert_eq!(density.scale, 1.0);
            assert!(!density.compact);
        }
    }

    #[test]
    fn shrink_by_width_or_height_and_restore() {
        let compact = UiDensity::from_size(MIN_WINDOW_SIZE);
        assert!(compact.compact);
        assert_eq!(compact.scale, MIN_UI_SCALE);
        let medium = UiDensity::from_size([260.0, 260.0]);
        assert!(medium.scale > compact.scale && medium.scale < 1.0);
        assert!(UiDensity::from_size([520.0, 180.0]).scale < 1.0);
        assert_eq!(UiDensity::from_size([520.0, 500.0]).scale, 1.0);
    }

    #[test]
    fn minimum_size_and_saved_compact_sizes() {
        assert_eq!(normalize_window_size([80.0, 90.0]), MIN_WINDOW_SIZE);
        assert_eq!(normalize_window_size([210.0, 160.0]), [210.0, 160.0]);
        assert_eq!(normalize_window_size([f32::NAN, 200.0]), DEFAULT_WINDOW_SIZE);
        assert_eq!(UiDensity::from_size([0.0, 0.0]).scale, 1.0);
    }

    #[test]
    fn automatically_enlarged_settings_do_not_change_saved_height() {
        let mut sizing = SettingsHeight::default();
        assert_eq!(sizing.adjust(140.0, 208.3), SettingsHeightChange {
            minimum: Some(209.0), expand_to: Some(209.0),
        });
        assert_eq!(sizing.adjust(140.0, 208.3), SettingsHeightChange::default());
        assert_eq!(sizing.logical_height(140.0), 140.0);
        assert_eq!(sizing.adjust(140.0, 208.3), SettingsHeightChange::default());
        assert_eq!(sizing.logical_height(209.0), 140.0);

        // A longer warning or the hotkey editor can require extra room.
        assert_eq!(sizing.adjust(209.0, 247.0).expand_to, Some(247.0));
        assert_eq!(sizing.logical_height(247.0), 140.0);
        sizing.reset();
        assert_eq!(sizing.logical_height(140.0), 140.0);
    }

    #[test]
    fn deliberate_user_resize_is_remembered_after_auto_expansion() {
        let mut sizing = SettingsHeight::default();
        sizing.adjust(150.0, 210.0);
        assert_eq!(sizing.logical_height(210.0), 150.0);
        assert_eq!(sizing.logical_height(260.0), 260.0);
        assert_eq!(sizing.logical_height(261.0), 261.0);
        assert_eq!(sizing.adjust(260.0, 200.0).expand_to, None);
    }

    #[test]
    fn uniform_scaling_is_not_cumulative() {
        let base = egui::Style::default();
        let density = UiDensity::from_size(MIN_WINDOW_SIZE);
        let small = scaled_style(&base, density);
        assert!(small.text_styles[&egui::TextStyle::Body].size < base.text_styles[&egui::TextStyle::Body].size);
        assert!(small.spacing.interact_size.y < base.spacing.interact_size.y);
        assert!(small.spacing.slider_width < base.spacing.slider_width);
        let restored = scaled_style(&base, UiDensity::from_size(DEFAULT_WINDOW_SIZE));
        assert_eq!(restored.text_styles, base.text_styles);
        assert_eq!(restored.spacing.item_spacing, base.spacing.item_spacing);
    }
}
