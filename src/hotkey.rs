//! Desktop-global shortcut. Create the manager on the native eframe UI thread.

use global_hotkey::{
    hotkey::{Code, HotKey, Modifiers},
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
};

use eframe::egui::{Event, Key};

macro_rules! shortcut_keys {
    ($($variant:ident => ($egui_key:ident, $native:ident, $label:literal),)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
        pub enum ShortcutKey { $($variant,)+ }
        impl ShortcutKey {
            const ALL: &'static [Self] = &[$(Self::$variant,)+];
            fn from_egui(key: Key) -> Option<Self> {
                match key { $(Key::$egui_key => Some(Self::$variant),)+ _ => None }
            }
            fn native(self) -> Code { match self { $(Self::$variant => Code::$native,)+ } }
            fn label(self) -> &'static str { match self { $(Self::$variant => $label,)+ } }
            fn from_label(label: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|key| key.label().eq_ignore_ascii_case(label))
            }
        }
    };
}

shortcut_keys! {
    A => (A, KeyA, "A"),
    B => (B, KeyB, "B"),
    C => (C, KeyC, "C"),
    D => (D, KeyD, "D"),
    E => (E, KeyE, "E"),
    F => (F, KeyF, "F"),
    G => (G, KeyG, "G"),
    H => (H, KeyH, "H"),
    I => (I, KeyI, "I"),
    J => (J, KeyJ, "J"),
    K => (K, KeyK, "K"),
    L => (L, KeyL, "L"),
    M => (M, KeyM, "M"),
    N => (N, KeyN, "N"),
    O => (O, KeyO, "O"),
    P => (P, KeyP, "P"),
    Q => (Q, KeyQ, "Q"),
    R => (R, KeyR, "R"),
    S => (S, KeyS, "S"),
    T => (T, KeyT, "T"),
    U => (U, KeyU, "U"),
    V => (V, KeyV, "V"),
    W => (W, KeyW, "W"),
    X => (X, KeyX, "X"),
    Y => (Y, KeyY, "Y"),
    Z => (Z, KeyZ, "Z"),
    Num0 => (Num0, Digit0, "0"),
    Num1 => (Num1, Digit1, "1"),
    Num2 => (Num2, Digit2, "2"),
    Num3 => (Num3, Digit3, "3"),
    Num4 => (Num4, Digit4, "4"),
    Num5 => (Num5, Digit5, "5"),
    Num6 => (Num6, Digit6, "6"),
    Num7 => (Num7, Digit7, "7"),
    Num8 => (Num8, Digit8, "8"),
    Num9 => (Num9, Digit9, "9"),
    F1 => (F1, F1, "F1"),
    F2 => (F2, F2, "F2"),
    F3 => (F3, F3, "F3"),
    F4 => (F4, F4, "F4"),
    F5 => (F5, F5, "F5"),
    F6 => (F6, F6, "F6"),
    F7 => (F7, F7, "F7"),
    F8 => (F8, F8, "F8"),
    F9 => (F9, F9, "F9"),
    F10 => (F10, F10, "F10"),
    F11 => (F11, F11, "F11"),
    F12 => (F12, F12, "F12"),
    ArrowUp => (ArrowUp, ArrowUp, "Up"),
    ArrowDown => (ArrowDown, ArrowDown, "Down"),
    ArrowLeft => (ArrowLeft, ArrowLeft, "Left"),
    ArrowRight => (ArrowRight, ArrowRight, "Right"),
    Space => (Space, Space, "Space"),
    Insert => (Insert, Insert, "Insert"),
    Home => (Home, Home, "Home"),
    End => (End, End, "End"),
    PageUp => (PageUp, PageUp, "PageUp"),
    PageDown => (PageDown, PageDown, "PageDown"),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct HotkeyConfig {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub command: bool,
    pub key: ShortcutKey,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self { ctrl: true, shift: true, alt: false, command: false, key: ShortcutKey::Num0 }
    }
}

impl HotkeyConfig {
    pub fn valid(self) -> bool {
        // Avoid grabbing ordinary typing keys system-wide without a modifier.
        self.ctrl || self.shift || self.alt || self.command || matches!(self.key,
            ShortcutKey::F1 | ShortcutKey::F2 | ShortcutKey::F3 | ShortcutKey::F4 |
            ShortcutKey::F5 | ShortcutKey::F6 | ShortcutKey::F7 | ShortcutKey::F8 |
            ShortcutKey::F9 | ShortcutKey::F10 | ShortcutKey::F11 | ShortcutKey::F12)
    }

    pub fn label(self) -> String {
        let mut parts = Vec::new();
        if self.ctrl { parts.push("Ctrl"); }
        if self.shift { parts.push("Shift"); }
        if self.alt { parts.push("Alt"); }
        if self.command { parts.push(if cfg!(target_os = "macos") { "Cmd" } else { "Super" }); }
        parts.push(self.key.label());
        parts.join("+")
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut config = Self { ctrl: false, shift: false, alt: false, command: false, key: ShortcutKey::Num0 };
        let mut key = None;
        for token in text.split('+').map(str::trim) {
            if key.is_some() { return Err("Modifiers must precede the key.".into()); }
            match token.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => config.ctrl = true,
                "shift" => config.shift = true,
                "alt" | "option" => config.alt = true,
                "cmd" | "command" | "super" | "win" => config.command = true,
                _ => key = ShortcutKey::from_label(token),
            }
            if key.is_none() && !matches!(token.to_ascii_lowercase().as_str(),
                "ctrl" | "control" | "shift" | "alt" | "option" | "cmd" | "command" | "super" | "win")
            {
                return Err("Use A–Z, 0–9, F1–F12, arrows, Space or navigation keys.".into());
            }
        }
        config.key = key.ok_or("Enter a key, e.g. Ctrl+Alt+F5.")?;
        if !config.valid() { return Err("Use at least one modifier, or an F1–F12 key.".into()); }
        Ok(config)
    }

    fn native(self) -> HotKey {
        let mut mods = Modifiers::empty();
        if self.ctrl { mods |= Modifiers::CONTROL; }
        if self.shift { mods |= Modifiers::SHIFT; }
        if self.alt { mods |= Modifiers::ALT; }
        if self.command { mods |= Modifiers::SUPER; }
        HotKey::new(Some(mods), self.key.native())
    }

    pub fn from_event(event: &Event) -> Option<Self> {
        let Event::Key { key, physical_key, pressed: true, repeat: false, modifiers, .. } = event else { return None; };
        let key = physical_key.and_then(ShortcutKey::from_egui).or_else(|| ShortcutKey::from_egui(*key))?;
        let config = Self {
            ctrl: modifiers.ctrl, shift: modifiers.shift, alt: modifiers.alt,
            command: modifiers.mac_cmd, key,
        };
        config.valid().then_some(config)
    }

    // Distinct combinations receive distinct relay ports. Keep the legacy
    // port for the default combo, so existing default-profile instances
    // can still share it. No nicknames or log contents are transmitted.
    fn bus_addr(self) -> SocketAddrV4 {
        let mask = (self.ctrl as u16) | ((self.shift as u16) << 1)
            | ((self.alt as u16) << 2) | ((self.command as u16) << 3);
        let port = if self == Self::default() { 47382 } else { 48000 + (self.key as u16) * 16 + mask };
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)
    }
}

pub fn local_shortcut_pressed(event: &Event, config: HotkeyConfig) -> bool {
    HotkeyConfig::from_event(event) == Some(config)
}

pub fn native_supported() -> bool {
    #[cfg(target_os = "linux")]
    if std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.eq_ignore_ascii_case("wayland"))
        || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
    {
        return false;
    }
    true
}

pub struct GlobalShortcut {
    // The manager and registered combo stay alive for this shortcut group.
    manager: GlobalHotKeyManager,
    config: HotkeyConfig,
    id: u32,
}

impl Drop for GlobalShortcut {
    fn drop(&mut self) {
        // Explicitly release the old combination when changing a binding,
        // rather than relying on platform-specific manager destruction.
        let _ = self.manager.unregister(self.config.native());
    }
}

impl GlobalShortcut {
    pub fn register(config: HotkeyConfig) -> Result<Self, String> {
        if !native_supported() {
            return Err("Global shortcuts are unavailable on native Wayland".into());
        }
        let manager = GlobalHotKeyManager::new().map_err(|error| error.to_string())?;
        let key = config.native();
        let id = key.id();
        manager.register(key).map_err(|error| error.to_string())?;
        Ok(Self { manager, config, id })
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
    config: HotkeyConfig,
    role: ShortcutRole,
    available: bool,
}

fn leader_role(config: HotkeyConfig) -> Result<ShortcutRole, String> {
    let socket = UdpSocket::bind(config.bus_addr()).map_err(|error| error.to_string())?;
    socket.set_nonblocking(true).map_err(|error| error.to_string())?;
    let shortcut = GlobalShortcut::register(config)?;
    Ok(ShortcutRole::Leader { socket, shortcut, peers: HashMap::new() })
}

fn recent(now: Instant, last: Option<Instant>, timeout: Duration) -> bool {
    last.is_some_and(|last| now.saturating_duration_since(last) < timeout)
}

impl SharedShortcut {
    pub fn new(config: HotkeyConfig) -> Self {
        if !native_supported() {
            return Self { config, role: ShortcutRole::Disabled, available: false };
        }
        match leader_role(config) {
            Ok(role) => Self { config, role, available: true },
            Err(error) => {
                match UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
                    .and_then(|socket| { socket.set_nonblocking(true)?; Ok(socket) })
                {
                    Ok(socket) => Self {
                        config,
                        role: ShortcutRole::Follower {
                            socket, last_ack: None, last_ping: None, last_takeover: Instant::now(),
                        },
                        available: false,
                    },
                    Err(_) => match GlobalShortcut::register(config) {
                        Ok(shortcut) => Self { config, role: ShortcutRole::Standalone(shortcut), available: true },
                        Err(_) => {
                            eprintln!("Global hotkey unavailable: {error}. Use {} while focused or double-click the overlay.", config.label());
                            Self { config, role: ShortcutRole::Disabled, available: false }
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
        let config = self.config;
        let bus_addr = config.bus_addr();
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
                    let _ = socket.send_to(JOIN, bus_addr);
                    *last_ping = Some(now);
                }
                for _ in 0..128 {
                    let Ok((count, from)) = socket.recv_from(&mut buffer) else { break; };
                    if from != SocketAddr::V4(bus_addr) { continue; }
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
            if let Ok(role) = leader_role(config) {
                self.role = role;
                self.available = true;
            } else if let Ok(shortcut) = GlobalShortcut::register(config) {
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
    use eframe::egui;
    use std::collections::HashSet;

    fn key_event(key: Key, physical_key: Option<Key>, pressed: bool, ctrl: bool, shift: bool) -> Event {
        Event::Key {
            key, physical_key, pressed, repeat: false,
            modifiers: egui::Modifiers { ctrl, shift, ..egui::Modifiers::default() },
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
    fn default_and_custom_shortcuts_use_physical_keys_and_exact_modifiers() {
        let default = HotkeyConfig::default();
        assert!(local_shortcut_pressed(&key_event(Key::Num0, None, true, true, true), default));
        assert!(local_shortcut_pressed(&key_event(Key::A, Some(Key::Num0), true, true, true), default));
        assert!(!local_shortcut_pressed(&key_event(Key::Num0, None, false, true, true), default));
        assert!(!local_shortcut_pressed(&key_event(Key::Num0, None, true, true, false), default));
        let custom = HotkeyConfig::parse("Ctrl+F10").unwrap();
        assert!(local_shortcut_pressed(&key_event(Key::F10, None, true, true, false), custom));
        assert!(!local_shortcut_pressed(&key_event(Key::F10, None, true, true, true), custom));
    }

    #[test]
    fn parse_and_persist_custom_shortcuts() {
        for input in ["Ctrl+Shift+0", "Ctrl+Alt+F5", "F12", "Cmd+Shift+Up", "Alt+Space"] {
            let config = HotkeyConfig::parse(input).unwrap();
            assert_eq!(HotkeyConfig::parse(&config.label()).unwrap(), config);
            let restored: HotkeyConfig = serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
            assert_eq!(restored, config);
        }
        for input in ["A", "0", "Ctrl", "Ctrl+", "Ctrl+A+Z", "Ctrl+Unknown"] {
            assert!(HotkeyConfig::parse(input).is_err());
        }
    }

    #[test]
    fn different_combos_have_distinct_relay_ports() {
        let mut ports = HashSet::new();
        for key in ShortcutKey::ALL {
            for mask in 0..16 {
                let config = HotkeyConfig {
                    ctrl: mask & 1 != 0, shift: mask & 2 != 0,
                    alt: mask & 4 != 0, command: mask & 8 != 0, key: *key,
                };
                assert!(ports.insert(config.bus_addr().port()));
            }
        }
        assert_eq!(HotkeyConfig::default().bus_addr().port(), 47382);
    }
}
