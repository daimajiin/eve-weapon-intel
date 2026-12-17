//! Temporary focus-only opacity. Keep the native window mapped so the
//! scheduled repaint, log tail and global shortcut can continue to run.

/// The native shadow is restored on show. User background transparency
/// is rendered separately and is never written into this state.
#[derive(Default)]
pub struct NativeVisibility {
    #[cfg(target_os = "macos")]
    saved_shadow: Option<objc2::runtime::Bool>,
}

impl NativeVisibility {
    pub fn apply(&mut self, frame: &eframe::Frame, hidden: bool) {
        #[cfg(target_os = "macos")]
        self.apply_macos(frame, hidden);
        #[cfg(not(target_os = "macos"))]
        let _ = (frame, hidden);
    }

    #[cfg(target_os = "macos")]
    fn apply_macos(&mut self, frame: &eframe::Frame, hidden: bool) {
        use objc2::{msg_send, runtime::{AnyObject, Bool}};
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        if !hidden && self.saved_shadow.is_none() {
            return;
        }
        let Ok(handle) = frame.window_handle() else { return; };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else { return; };
        // SAFETY: eframe calls App::update on the AppKit main thread.
        // The borrowed window handle keeps the NSView valid for this call.
        // Its NSWindow is used immediately and never stored or transferred
        // to another thread. CGFloat is f64 on the supported arm64 macOS.
        unsafe {
            let view = handle.ns_view.as_ptr().cast::<AnyObject>();
            let window: *mut AnyObject = msg_send![view, window];
            if window.is_null() {
                return;
            }
            let alpha: f64 = msg_send![window, alphaValue];
            let has_shadow: Bool = msg_send![window, hasShadow];
            if hidden {
                // AppKit/WindowServer can retain the shadow of a previously
                // opaque surface after egui clears its framebuffer. Hide the
                // complete native window (including its outline), not just
                // the application background; keep it mapped and non-key.
                self.saved_shadow.get_or_insert(has_shadow);
                if has_shadow.as_bool() {
                    let _: () = msg_send![window, setHasShadow: Bool::NO];
                }
                if alpha != 0.0 {
                    let _: () = msg_send![window, setAlphaValue: 0.0_f64];
                }
            } else if let Some(shadow) = self.saved_shadow.take() {
                // Restore native opacity to normal; the saved per-character
                // percentage is reapplied by egui's background renderer.
                if alpha != 1.0 {
                    let _: () = msg_send![window, setAlphaValue: 1.0_f64];
                }
                if has_shadow.as_bool() != shadow.as_bool() {
                    let _: () = msg_send![window, setHasShadow: shadow];
                }
                let _: () = msg_send![window, invalidateShadow];
            }
        }
    }
}
