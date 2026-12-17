//! Foreground-window filtering. The renderer remains alive, and monitoring
//! continues even when we paint no overlay content.

use crate::profiles::same_character;
use std::time::{Duration, Instant};

const FOCUS_POLL_INTERVAL: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FocusStatus {
    #[default]
    Off,
    NoCharacter,
    Unsupported,
    PermissionRequired,
    Unavailable,
    Match,
    OtherWindow,
}

pub fn matches_character_title(title: &str, character: &str) -> bool {
    if character.trim().is_empty() { return false; }
    // A nickname substring is not sufficient (Alpha vs Alpha Alt), and the
    // application's own title must not be mistaken for an EVE game client.
    [" - ", " — ", " – ", ": "].iter().any(|separator| {
        title.trim().split_once(*separator).is_some_and(|(prefix, name)| {
            (prefix.trim().eq_ignore_ascii_case("EVE") || prefix.trim().eq_ignore_ascii_case("EVE Online"))
                && same_character(name, character)
        })
    })
}

pub fn should_hide(enabled: bool, editing: bool, shortcut_available: bool, status: FocusStatus) -> bool {
    // When the platform cannot identify windows, or the global recovery
    // shortcut is unavailable, keep a visible, recoverable overlay.
    enabled && !editing && shortcut_available
        && matches!(status, FocusStatus::OtherWindow | FocusStatus::Unavailable)
}

#[cfg(target_os = "macos")]
#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

#[cfg(target_os = "macos")]
pub fn request_permission() -> bool {
    // Invoked only by the explicit button in settings. We read window titles,
    // never capture screenshots or screen pixels.
    unsafe { CGRequestScreenCaptureAccess() }
}

fn probe(character: &str) -> FocusStatus {
    #[cfg(target_os = "linux")]
    if !crate::hotkey::native_supported() {
        return FocusStatus::Unsupported;
    }
    #[cfg(target_os = "macos")]
    if !unsafe { CGPreflightScreenCaptureAccess() } {
        return FocusStatus::PermissionRequired;
    }

    match active_win_pos_rs::get_active_window() {
        Ok(window) if window.process_id as u64 != u64::from(std::process::id())
            && matches_character_title(&window.title, character) => FocusStatus::Match,
        Ok(_) => FocusStatus::OtherWindow,
        Err(_) => FocusStatus::Unavailable,
    }
}

#[derive(Default)]
pub struct FocusTracker {
    target: Option<String>,
    last_poll: Option<Instant>,
    status: FocusStatus,
}

impl FocusTracker {
    pub fn status(&self) -> FocusStatus {
        self.status
    }

    pub fn invalidate(&mut self) {
        self.last_poll = None;
    }

    pub fn update(&mut self, now: Instant, enabled: bool, character: Option<&str>) {
        if !enabled {
            self.target = None;
            self.last_poll = None;
            self.status = FocusStatus::Off;
            return;
        }
        let Some(character) = character.filter(|name| !name.trim().is_empty()) else {
            self.target = None;
            self.last_poll = None;
            self.status = FocusStatus::NoCharacter;
            return;
        };
        if !self.target.as_deref().is_some_and(|target| same_character(target, character)) {
            self.target = Some(character.to_owned());
            self.last_poll = None;
        }
        if self.last_poll.is_some_and(|last| now.saturating_duration_since(last) < FOCUS_POLL_INTERVAL) {
            return;
        }
        self.last_poll = Some(now);
        // Keep Cocoa/desktop window queries on the native UI thread, not a
        // spawned worker with platform-specific thread-affinity problems.
        self.status = probe(character);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_character_window_matching() {
        assert!(matches_character_title("EVE - Alpha Pilot", "alpha pilot"));
        assert!(matches_character_title("EVE Online — Alpha Pilot", "Alpha Pilot"));
        assert!(matches_character_title("EVE - Игрок", "игрок"));
        for title in ["EVE", "EVE - Alpha Pilot Alt", "EVE - Other", "EVE Weapon Intel — Alpha Pilot",
                      "Browser - EVE - Alpha Pilot", "EVE - Alpha Pilot - Browser"] {
            assert!(!matches_character_title(title, "Alpha Pilot"), "{title}");
        }
        assert!(!matches_character_title("EVE - ", ""));
    }

    #[test]
    fn settings_are_always_visible_and_only_matching_overlay_is_shown() {
        assert!(!should_hide(false, false, true, FocusStatus::OtherWindow));
        assert!(!should_hide(true, true, true, FocusStatus::OtherWindow));
        assert!(!should_hide(true, false, true, FocusStatus::Match));
        assert!(should_hide(true, false, true, FocusStatus::OtherWindow));
        assert!(should_hide(true, false, true, FocusStatus::Unavailable));
        for status in [FocusStatus::Unsupported, FocusStatus::NoCharacter, FocusStatus::PermissionRequired] {
            assert!(!should_hide(true, false, true, status));
        }
        assert!(!should_hide(true, false, false, FocusStatus::OtherWindow));
    }

    #[test]
    fn disabling_filter_and_missing_listener_do_not_probe_native_window() {
        let mut tracker = FocusTracker::default();
        tracker.update(Instant::now(), false, Some("Alpha"));
        assert_eq!(tracker.status(), FocusStatus::Off);
        tracker.update(Instant::now(), true, None);
        assert_eq!(tracker.status(), FocusStatus::NoCharacter);
    }
}
