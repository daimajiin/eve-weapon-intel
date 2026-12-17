//! Edit-mode inactivity clock. Independent of the renderer and OS window APIs.

use std::time::{Duration, Instant};

pub const EDIT_IDLE_TIMEOUT: Duration = Duration::from_secs(7);

#[derive(Debug)]
pub struct OverlayMode {
    // None means the borderless overlay is active.
    last_edit_activity: Option<Instant>,
    auto_overlay: bool,
}

impl OverlayMode {
    pub fn editing(now: Instant) -> Self {
        Self { last_edit_activity: Some(now), auto_overlay: true }
    }

    pub fn auto_overlay(&self) -> bool {
        self.auto_overlay
    }

    /// Enabling starts a fresh seven-second interval. Disabling removes
    /// the countdown without changing the decorated settings window.
    pub fn set_auto_overlay(&mut self, enabled: bool, now: Instant) {
        if self.auto_overlay != enabled {
            self.auto_overlay = enabled;
            self.activity(now);
        }
    }

    pub fn is_editing(&self) -> bool {
        self.last_edit_activity.is_some()
    }

    /// A mouse-transparent window cannot be recovered by double-clicking it.
    /// Require a registered global shortcut before disabling native hit testing.
    pub fn mouse_passthrough(&self, global_shortcut_registered: bool) -> bool {
        !self.is_editing() && global_shortcut_registered
    }

    /// Returns true only when switching from overlay to edit mode.
    pub fn open_settings(&mut self, now: Instant) -> bool {
        let was_overlay = !self.is_editing();
        self.last_edit_activity = Some(now);
        was_overlay
    }

    pub fn activity(&mut self, now: Instant) {
        if self.is_editing() {
            self.last_edit_activity = Some(now);
        }
    }

    /// Round up so the counter begins at 7, then reads 6, 5, ..., 1.
    pub fn seconds_left(&self, now: Instant) -> Option<u64> {
        if !self.auto_overlay { return None; }
        self.last_edit_activity.map(|last| {
            let remaining = EDIT_IDLE_TIMEOUT.saturating_sub(now.saturating_duration_since(last));
            remaining.as_secs() + if remaining.subsec_nanos() != 0 { 1 } else { 0 }
        })
    }

    /// Switch at the exact deadline, not at the start of the final second.
    pub fn expire(&mut self, now: Instant) -> bool {
        if self.seconds_left(now) == Some(0) {
            self.last_edit_activity = None;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_passthrough_is_enabled_only_in_recoverable_overlay() {
        let start = Instant::now();
        let mut mode = OverlayMode::editing(start);
        assert!(!mode.mouse_passthrough(true));
        assert!(!mode.mouse_passthrough(false));
        assert!(mode.expire(start + EDIT_IDLE_TIMEOUT));
        assert!(mode.mouse_passthrough(true));
        // Wayland or a conflicting hotkey: leave the fallback clickable.
        assert!(!mode.mouse_passthrough(false));
        assert!(mode.open_settings(start + Duration::from_secs(8)));
        assert!(!mode.mouse_passthrough(true));
        assert!(!mode.mouse_passthrough(false));
    }

    #[test]
    fn disabled_auto_overlay_keeps_edit_mode_until_reenabled() {
        let start = Instant::now();
        let mut mode = OverlayMode::editing(start);
        mode.set_auto_overlay(false, start + Duration::from_secs(6));
        let later = start + Duration::from_secs(60);
        assert!(mode.is_editing());
        assert_eq!(mode.seconds_left(later), None);
        assert!(!mode.expire(later));
        assert!(!mode.mouse_passthrough(true));
        mode.open_settings(later);
        assert_eq!(mode.seconds_left(later), None);
        mode.set_auto_overlay(true, later);
        assert_eq!(mode.seconds_left(later), Some(7));
        assert!(!mode.expire(later + Duration::from_secs(6)));
        assert!(mode.expire(later + Duration::from_secs(7)));
    }

    #[test]
    fn displays_seven_through_one_then_enters_overlay() {
        let start = Instant::now();
        let mut mode = OverlayMode::editing(start);
        for elapsed in 0..7 {
            let now = start + Duration::from_secs(elapsed);
            assert_eq!(mode.seconds_left(now), Some(7 - elapsed));
            assert!(!mode.expire(now));
        }
        assert_eq!(mode.seconds_left(start + Duration::from_millis(6999)), Some(1));
        assert!(mode.expire(start + Duration::from_secs(7)));
        assert!(!mode.is_editing());
        assert_eq!(mode.seconds_left(start + Duration::from_secs(7)), None);
        assert!(!mode.expire(start + Duration::from_secs(10)));
    }

    #[test]
    fn changes_restart_full_idle_interval() {
        let start = Instant::now();
        let mut mode = OverlayMode::editing(start);
        let change = start + Duration::from_secs(6);
        mode.activity(change);
        assert_eq!(mode.seconds_left(change), Some(7));
        assert!(!mode.expire(start + Duration::from_secs(7)));
        let second_change = change + Duration::from_secs(6);
        mode.activity(second_change);
        assert!(!mode.expire(second_change + Duration::from_millis(6999)));
        assert!(mode.expire(second_change + Duration::from_secs(7)));
    }

    #[test]
    fn hotkey_reopens_and_refreshes_but_background_events_do_not_open() {
        let start = Instant::now();
        let mut mode = OverlayMode::editing(start);
        assert!(mode.expire(start + Duration::from_secs(7)));
        mode.activity(start + Duration::from_secs(8));
        assert!(!mode.is_editing());
        let reopen = start + Duration::from_secs(9);
        assert!(mode.open_settings(reopen));
        assert_eq!(mode.seconds_left(reopen), Some(7));
        assert!(!mode.open_settings(reopen + Duration::from_secs(5)));
        assert_eq!(mode.seconds_left(reopen + Duration::from_secs(5)), Some(7));
    }
}
