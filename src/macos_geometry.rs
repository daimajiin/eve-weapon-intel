//! Preserve the screen position of a macOS viewport's client area while
//! AppKit adds/removes the title bar or programmatically resizes the window.
//! Only the native outer position is writable through egui. Correct it
//! using the *new* measured frame insets, not a hard-coded title-bar height.

use std::time::{Duration, Instant};

type Position = [f32; 2];
const RESTORE_TIMEOUT: Duration = Duration::from_millis(650);
const TOLERANCE: f32 = 0.75;
const MIN_SETTLE_TIME: Duration = Duration::from_millis(60);
#[cfg(target_os = "macos")]
const REPAINT_INTERVAL: Duration = Duration::from_millis(16);

#[derive(Clone, Copy, Debug)]
struct Restore {
    target: Position,
    deadline: Instant,
    not_before: Instant,
    matching_frames: u8,
    attempted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Placement {
    Idle,
    Waiting,
    Move(Position),
}

#[derive(Default)]
pub struct ContentAnchor {
    last_inner: Option<Position>,
    last_outer: Option<Position>,
    last_decorated_inset: Option<Position>,
    restore: Option<Restore>,
}

fn finite(position: Option<Position>) -> Option<Position> {
    position.filter(|p| p.iter().all(|v| v.is_finite()))
}

impl ContentAnchor {
    pub fn from_saved(saved: Option<Position>, now: Instant) -> Self {
        let mut anchor = Self::default();
        anchor.begin(saved, now);
        anchor
    }

    /// Call before issuing commands that can alter the window frame.
    /// During an existing transition, retain its original content anchor.
    pub fn begin(&mut self, current_inner: Option<Position>, now: Instant) {
        let target = self.restore.map(|restore| restore.target)
            .or(finite(current_inner))
            .or(self.last_inner);
        self.restore = target.map(|target| Restore {
            target, deadline: now + RESTORE_TIMEOUT,
            not_before: now + MIN_SETTLE_TIME, matching_frames: 0, attempted: false,
        });
    }

    pub fn last_outer(&self) -> Option<Position> { self.last_outer }

    fn observe(&mut self, outer: Option<Position>, inner: Option<Position>, decorated: bool, now: Instant) -> Placement {
        let outer = finite(outer);
        let inner = finite(inner);
        if let Some(restore) = self.restore.as_mut() {
            if !restore.attempted {
                // Initial creation/rendering can be slower than a regular
                // frame. Start the retry budget when we can first observe.
                restore.attempted = true;
                restore.deadline = now + RESTORE_TIMEOUT;
                restore.not_before = now + MIN_SETTLE_TIME;
            }
            if now < restore.deadline {
                if let (Some(outer), Some(inner)) = (outer, inner) {
                    let delta = [restore.target[0] - inner[0], restore.target[1] - inner[1]];
                    if delta.iter().any(|d| d.abs() >= TOLERANCE) {
                        restore.matching_frames = 0;
                        let position = [outer[0] + delta[0], outer[1] + delta[1]];
                        return if finite(Some(position)).is_some() {
                            Placement::Move(position)
                        } else { Placement::Waiting };
                    }
                    // One frame may still contain the pre-decoration geometry.
                    // Confirm on a second frame before accepting coordinates.
                    restore.matching_frames = restore.matching_frames.saturating_add(1);
                    if restore.matching_frames < 2 || now < restore.not_before {
                        return Placement::Waiting;
                    }
                } else {
                    return Placement::Waiting;
                }
            }
            // Do not chase an impossible position forever (e.g. a display
            // was disconnected or AppKit clamps a title bar to the screen).
            self.restore = None;
        }
        if decorated {
            if let (Some(outer), Some(inner)) = (outer, inner) {
                self.last_decorated_inset = finite(Some([inner[0] - outer[0], inner[1] - outer[1]]));
            }
        }
        self.last_inner = inner.or(self.last_inner);
        self.last_outer = outer.or(self.last_outer);
        Placement::Idle
    }

    /// True while native geometry is settling. Call before tracking/saving
    /// user geometry so automatic corrections do not restart the edit timer.
    #[cfg(target_os = "macos")]
    pub fn update(&mut self, ctx: &eframe::egui::Context, decorated: bool) -> bool {
        use eframe::egui;
        let (outer, inner) = ctx.input(|input| {
            let viewport = input.viewport();
            (
                viewport.outer_rect.map(|r| [r.min.x, r.min.y]),
                viewport.inner_rect.map(|r| [r.min.x, r.min.y]),
            )
        });
        match self.observe(outer, inner, decorated, Instant::now()) {
            Placement::Idle => false,
            Placement::Waiting => {
                ctx.request_repaint_after(REPAINT_INTERVAL);
                true
            }
            Placement::Move([x, y]) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, y)));
                ctx.request_repaint_after(REPAINT_INTERVAL);
                true
            }
        }
    }

    /// Initial correction in the same command batch as the decoration
    /// change. Verify the frame actually obtained after AppKit applies it.
    fn initial_outer(&self, decorated: bool) -> Option<Position> {
        let target = self.restore?.target;
        let inset = if decorated { self.last_decorated_inset? } else { [0.0, 0.0] };
        finite(Some([target[0] - inset[0], target[1] - inset[1]]))
    }

    #[cfg(target_os = "macos")]
    pub fn place_for_mode(&self, ctx: &eframe::egui::Context, decorated: bool) {
        use eframe::egui;
        if let Some([x, y]) = self.initial_outer(decorated) {
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, y)));
        }
    }

    #[cfg(target_os = "macos")]
    pub fn begin_from_viewport(&mut self, ctx: &eframe::egui::Context) {
        let inner = ctx.input(|input| input.viewport().inner_rect.map(|r| [r.min.x, r.min.y]));
        self.begin(inner, Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_bar_round_trip_keeps_client_origin_and_negative_coordinates() {
        let t = Instant::now();
        let decorated_outer = [-550.0, 100.0];
        let client = [-547.0, 128.0];
        let mut anchor = ContentAnchor::default();
        assert_eq!(anchor.observe(Some(decorated_outer), Some(client), true, t), Placement::Idle);
        anchor.begin(None, t);
        assert_eq!(anchor.initial_outer(false), Some(client));
        // AppKit removes the title bar and keeps the old frame origin.
        assert_eq!(anchor.observe(Some(decorated_outer), Some(decorated_outer), false, t),
            Placement::Move(client));
        assert_eq!(anchor.observe(Some(client), Some(client), false, t), Placement::Waiting);
        let t = t + MIN_SETTLE_TIME;
        assert_eq!(anchor.observe(Some(client), Some(client), false, t), Placement::Idle);
        assert_eq!(anchor.last_outer(), Some(client));

        anchor.begin(None, t);
        assert_eq!(anchor.initial_outer(true), Some(decorated_outer));
        // Adding a differently sized title bar moves the inner rect again.
        assert_eq!(anchor.observe(Some(client), Some([-544.0, 156.0]), true, t),
            Placement::Move(decorated_outer));
        assert_eq!(anchor.observe(Some(decorated_outer), Some(client), true, t), Placement::Waiting);
        assert_eq!(anchor.observe(Some(decorated_outer), Some(client), true, t + MIN_SETTLE_TIME), Placement::Idle);
        assert_eq!(anchor.last_outer(), Some(decorated_outer));
    }

    #[test]
    fn stale_frames_and_temporary_resize_do_not_replace_anchor() {
        let t = Instant::now();
        let origin = [100.0, 130.0];
        let mut anchor = ContentAnchor::from_saved(Some(origin), t);
        assert_eq!(anchor.observe(Some([100.0, 100.0]), Some(origin), true, t), Placement::Waiting);
        // Even repeated immediate-mode layout passes do not settle early.
        assert_eq!(anchor.observe(Some([100.0, 100.0]), Some(origin), true, t), Placement::Waiting);
        let t = t + Duration::from_millis(10);
        anchor.begin(Some([100.0, 80.0]), t);
        assert_eq!(anchor.observe(Some([100.0, 50.0]), Some([100.0, 80.0]), true, t),
            Placement::Move([100.0, 100.0]));
        assert_eq!(anchor.observe(Some([100.0, 100.0]), Some(origin), true, t), Placement::Waiting);
        let t = t + MIN_SETTLE_TIME;
        assert_eq!(anchor.observe(Some([100.0, 100.0]), Some(origin), true, t), Placement::Idle);

        // A genuine user move after the transition becomes the next anchor.
        let moved = [300.0, 330.0];
        assert_eq!(anchor.observe(Some([300.0, 300.0]), Some(moved), true, t), Placement::Idle);
        anchor.begin(None, t);
        assert_eq!(anchor.observe(Some([300.0, 300.0]), Some([300.0, 300.0]), false, t),
            Placement::Move(moved));
    }

    #[test]
    fn missing_rectangles_or_clamped_positions_have_a_bounded_retry() {
        let t = Instant::now();
        let mut anchor = ContentAnchor::from_saved(Some([-5000.0, 200.0]), t);
        assert_eq!(anchor.observe(None, None, false, t), Placement::Waiting);
        let actual = [100.0, 200.0];
        assert_eq!(anchor.observe(Some(actual), Some(actual), false, t), Placement::Move([-5000.0, 200.0]));
        let t = t + RESTORE_TIMEOUT;
        assert_eq!(anchor.observe(Some(actual), Some(actual), false, t), Placement::Idle);
        assert_eq!(anchor.last_outer(), Some(actual));
        anchor.begin(None, t);
        assert_eq!(anchor.observe(Some(actual), Some(actual), false, t), Placement::Waiting);
    }
}
