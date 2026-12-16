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
