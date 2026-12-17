//! Desktop-global shortcut. Create the manager on the native eframe UI thread.

use global_hotkey::{
    hotkey::{Code, HotKey, Modifiers},
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
};

pub const SHORTCUT_LABEL: &str = "Ctrl+Shift+0";

// Match the physical top-row zero as well as a logical zero. Shift+0 can
// produce a punctuation symbol in the active keyboard layout.
pub fn local_shortcut_pressed(event: &eframe::egui::Event) -> bool {
    use eframe::egui::{Event, Key};
    match event {
        Event::Key { key, physical_key, pressed: true, modifiers, .. } => {
            modifiers.ctrl && modifiers.shift && !modifiers.alt && !modifiers.mac_cmd
                && (*key == Key::Num0 || *physical_key == Some(Key::Num0))
        }
        _ => false,
    }
}

pub struct GlobalShortcut {
    // Registration stays alive for the lifetime of the app.
    _manager: GlobalHotKeyManager,
    id: u32,
}

impl GlobalShortcut {
    pub fn register() -> Result<Self, String> {
        // The global-hotkey crate supports X11, not native Wayland. Avoid
        // claiming a global registration that works only for XWayland apps.
        #[cfg(target_os = "linux")]
        if std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.eq_ignore_ascii_case("wayland"))
            || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        {
            return Err("Global shortcuts are unavailable on native Wayland".into());
        }

        let manager = GlobalHotKeyManager::new().map_err(|error| error.to_string())?;
        let key = HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::Digit0);
        let id = key.id();
        manager.register(key).map_err(|error| error.to_string())?;
        Ok(Self { _manager: manager, id })
    }

    pub fn take_pressed(&self) -> bool {
        // Drain releases and unrelated events too, so the queue does not grow.
        let mut pressed = false;
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if event.id == self.id && event.state == HotKeyState::Pressed {
                pressed = true;
            }
        }
        pressed
    }
}

// Only one desktop-global registration is normally allowed. Share that
// registration with the other running copies over a loopback-only datagram
// channel. No combat logs, settings, character names or external traffic.
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

const BUS_ADDR: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 47382);
const JOIN: &[u8] = b"EWI-HOTKEY-1 JOIN";
const ACK: &[u8] = b"EWI-HOTKEY-1 ACK";
const EDIT: &[u8] = b"EWI-HOTKEY-1 EDIT";
const PING_INTERVAL: Duration = Duration::from_millis(500);
const PEER_TIMEOUT: Duration = Duration::from_secs(3);
const TAKEOVER_INTERVAL: Duration = Duration::from_secs(3);

enum ShortcutRole {
    Leader {
        socket: UdpSocket,
        shortcut: GlobalShortcut,
        peers: HashMap<SocketAddr, Instant>,
    },
    Follower {
        socket: UdpSocket,
        last_ack: Option<Instant>,
        last_ping: Option<Instant>,
        last_takeover: Instant,
    },
    Standalone(GlobalShortcut),
    Disabled,
}

pub struct SharedShortcut {
    role: ShortcutRole,
    available: bool,
}

fn leader_role() -> Result<ShortcutRole, String> {
    let socket = UdpSocket::bind(BUS_ADDR).map_err(|error| error.to_string())?;
    socket.set_nonblocking(true).map_err(|error| error.to_string())?;
    let shortcut = GlobalShortcut::register()?;
    Ok(ShortcutRole::Leader { socket, shortcut, peers: HashMap::new() })
}

fn recent(now: Instant, last: Option<Instant>, timeout: Duration) -> bool {
    last.is_some_and(|last| now.saturating_duration_since(last) < timeout)
}

impl SharedShortcut {
    pub fn new() -> Self {
        // Do not repeatedly attempt unsupported Wayland registrations.
        #[cfg(target_os = "linux")]
        if std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.eq_ignore_ascii_case("wayland"))
            || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        {
            return Self { role: ShortcutRole::Disabled, available: false };
        }
        match leader_role() {
            Ok(role) => Self { role, available: true },
            Err(error) => {
                match UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
                    .and_then(|socket| { socket.set_nonblocking(true)?; Ok(socket) })
                {
                    Ok(socket) => Self {
                        role: ShortcutRole::Follower {
                            socket, last_ack: None, last_ping: None, last_takeover: Instant::now(),
                        },
                        available: false,
                    },
                    // If the local communication channel is unavailable, an
                    // independent registration is still safe if the OS permits it.
                    Err(_) => match GlobalShortcut::register() {
                        Ok(shortcut) => Self { role: ShortcutRole::Standalone(shortcut), available: true },
                        Err(_) => {
                            eprintln!("Global hotkey unavailable: {error}. Use {SHORTCUT_LABEL} while focused or double-click the overlay.");
                            Self { role: ShortcutRole::Disabled, available: false }
                        }
                    },
                }
            }
        }
    }

    pub fn is_available(&self) -> bool {
        self.available
    }

    /// Called on the UI/event-loop thread so both the native registration
    /// and any takeover happen on the correct platform thread.
    pub fn poll(&mut self, now: Instant) -> bool {
        let mut pressed = false;
        let mut take_over = false;
        let mut buffer = [0u8; 128];
        match &mut self.role {
            ShortcutRole::Leader { socket, shortcut, peers } => {
                for _ in 0..128 {
                    let Ok((count, from)) = socket.recv_from(&mut buffer) else { break; };
                    if from.ip().is_loopback() && &buffer[..count] == JOIN {
                        peers.insert(from, now);
                        let _ = socket.send_to(ACK, from);
                    }
                }
                peers.retain(|_, seen| recent(now, Some(*seen), PEER_TIMEOUT));
                if shortcut.take_pressed() {
                    pressed = true;
                    for peer in peers.keys() {
                        let _ = socket.send_to(EDIT, peer);
                    }
                }
                self.available = true;
            }
            ShortcutRole::Follower { socket, last_ack, last_ping, last_takeover } => {
                if !recent(now, *last_ping, PING_INTERVAL) {
                    let _ = socket.send_to(JOIN, BUS_ADDR);
                    *last_ping = Some(now);
                }
                for _ in 0..128 {
                    let Ok((count, from)) = socket.recv_from(&mut buffer) else { break; };
                    if from != SocketAddr::V4(BUS_ADDR) { continue; }
                    if &buffer[..count] == ACK {
                        *last_ack = Some(now);
                    } else if &buffer[..count] == EDIT {
                        *last_ack = Some(now);
                        pressed = true;
                    }
                }
                self.available = recent(now, *last_ack, PEER_TIMEOUT);
                if !self.available && now.saturating_duration_since(*last_takeover) >= TAKEOVER_INTERVAL {
                    *last_takeover = now;
                    take_over = true;
                }
            }
            ShortcutRole::Standalone(shortcut) => {
                pressed = shortcut.take_pressed();
                self.available = true;
            }
            ShortcutRole::Disabled => self.available = false,
        }
        // If the owner exits, the remaining instances compete to take over.
        // UDP binding elects exactly one before it registers the shortcut.
        if take_over {
            if let Ok(role) = leader_role() {
                self.role = role;
                self.available = true;
            } else if let Ok(shortcut) = GlobalShortcut::register() {
                // A different local service may already own the relay port.
                // Keep a working native shortcut if the OS permits it.
                self.role = ShortcutRole::Standalone(shortcut);
                self.available = true;
            }
        }
        pressed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Key, Modifiers};

    fn key_event(key: Key, physical_key: Option<Key>, pressed: bool, ctrl: bool, shift: bool) -> Event {
        Event::Key {
            key,
            physical_key,
            pressed,
            repeat: false,
            modifiers: Modifiers { ctrl, shift, ..Modifiers::default() },
        }
    }

    #[test]
    fn click_through_requires_a_recent_owner_heartbeat() {
        let start = Instant::now();
        assert!(!recent(start, None, PEER_TIMEOUT));
        assert!(recent(start + Duration::from_millis(2999), Some(start), PEER_TIMEOUT));
        assert!(!recent(start + Duration::from_secs(3), Some(start), PEER_TIMEOUT));
    }

    #[test]
    fn shortcut_accepts_logical_or_physical_zero_with_both_modifiers() {
        assert!(local_shortcut_pressed(&key_event(Key::Num0, None, true, true, true)));
        assert!(local_shortcut_pressed(&key_event(Key::A, Some(Key::Num0), true, true, true)));
        assert!(!local_shortcut_pressed(&key_event(Key::Num0, None, false, true, true)));
        assert!(!local_shortcut_pressed(&key_event(Key::Num0, None, true, true, false)));
        assert!(!local_shortcut_pressed(&key_event(Key::Num0, None, true, false, true)));
        assert!(!local_shortcut_pressed(&key_event(Key::F10, Some(Key::F10), true, true, true)));
    }
}
