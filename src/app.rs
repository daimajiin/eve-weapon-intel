use eframe::egui::{self, Color32, RichText};
use crate::ui_layout::{normalize_window_size, scaled_style, UiDensity, SettingsHeight, DEFAULT_WINDOW_SIZE, MIN_WINDOW_SIZE};
use crate::hotkey::{self, local_shortcut_pressed, HotkeyConfig, SharedShortcut};
use crate::focus::{self, FocusStatus, FocusTracker};
use crate::native_visibility::NativeVisibility;
use crate::outgoing::OutgoingMonitor;
use crate::outgoing_window::{HitPalette, OutgoingWindow, OutgoingWindowSettings, WindowAppearance};
use crate::overlay::OverlayMode;
use crate::profiles::{same_character, SettingsStore};
use crate::log_discovery::{default_log_directories, is_newer_than, read_header, LogDiscovery};
use crate::damage::{DamageSession, DamageSource, utc_now_millis,
    DEFAULT_DAMAGE_RESET_SECS, MIN_DAMAGE_RESET_SECS, MAX_DAMAGE_RESET_SECS};
use crate::neutralizer::{NeutralizerCounter, observation_window_ms, timestamp_millis};
use eve_log_parser::{parse_reader, canonical_type_name, is_ship_name, is_npc_name, locale, encoding::LogEncoding, Direction, EnergyAction, ParseReport, ParsedEvent, Perspective, WarpAction};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(300);
const RECENT_BRIGHT_SECS: u64 = 15;
const RECENT_ACTIVE_SECS: u64 = 60;
const DEFAULT_TRANSPARENCY_PERCENT: u8 = 28;
const MAX_TRANSPARENCY_PERCENT: u8 = 100;

// Percent describes transparency (0 is opaque), not opacity.
// A default of 28% reproduces the previous background alpha of 184.
fn background_alpha(enabled: bool, transparency_percent: u8) -> u8 {
    if !enabled {
        return 255;
    }
    let opacity = 100 - u16::from(transparency_percent.min(MAX_TRANSPARENCY_PERCENT));
    ((255 * opacity + 50) / 100) as u8
}


#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct AppSettings {
    pub sort_by_damage: bool,
    pub hide_npc: bool,
    pub hotkey: HotkeyConfig,
    pub focus_only: bool,
    pub auto_overlay: bool,
    pub show_outgoing: bool,
    pub outgoing_newest_left: bool,
    pub outgoing_hit_palette: HitPalette,
    pub outgoing_window: OutgoingWindowSettings,
    pub log_directory: Option<PathBuf>,
    pub always_on_top: bool,
    pub semi_transparent: bool,
    pub transparency_percent: u8,
    pub stale_window_minutes: f32,
    #[serde(alias = "damage_window_seconds")]
    pub damage_reset_seconds: u64,
    pub window_position: Option<[f32; 2]>,
    // Physical client origin on Windows. Older profiles still use the
    // existing logical outer position until first successful placement.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub windows_client_position: Option<[i32; 2]>,
    // Logical desktop position of the content area, independent of title bar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub macos_client_position: Option<[f32; 2]>,
    pub window_size: [f32; 2],
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            sort_by_damage: false,
            hide_npc: false,
            hotkey: HotkeyConfig::default(),
            focus_only: false,
            auto_overlay: true,
            show_outgoing: false,
            outgoing_newest_left: false,
            outgoing_hit_palette: HitPalette::default(),
            outgoing_window: OutgoingWindowSettings::default(),
            log_directory: None,
            always_on_top: false,
            semi_transparent: false,
            transparency_percent: DEFAULT_TRANSPARENCY_PERCENT,
            stale_window_minutes: 5.0,
            damage_reset_seconds: DEFAULT_DAMAGE_RESET_SECS,
            window_position: None,
            windows_client_position: None,
            macos_client_position: None,
            window_size: DEFAULT_WINDOW_SIZE,
        }
    }
}

impl AppSettings {
    pub(crate) fn normalized(mut self) -> Self {
        if !self.stale_window_minutes.is_finite() {
            self.stale_window_minutes = 5.0;
        }
        self.stale_window_minutes = self.stale_window_minutes.clamp(1.0, 15.0);
        self.damage_reset_seconds = self.damage_reset_seconds.clamp(MIN_DAMAGE_RESET_SECS, MAX_DAMAGE_RESET_SECS);
        self.transparency_percent = self.transparency_percent.min(MAX_TRANSPARENCY_PERCENT);

        if self.log_directory.as_ref().is_some_and(|p| p.as_os_str().is_empty()) {
            self.log_directory = None;
        }
        self.window_size = normalize_window_size(self.window_size);
        self.outgoing_window = self.outgoing_window.normalized();
        self.macos_client_position = self.macos_client_position
            .filter(|position| position.iter().all(|coordinate| coordinate.is_finite()));
        if !self.hotkey.valid() {
            self.hotkey = HotkeyConfig::default();
        }

        if let Some(position) = self.window_position {
            if !position[0].is_finite() || !position[1].is_finite() {
                self.window_position = None;
            }
        }

        self
    }
}

#[derive(Clone, Copy, Debug)]
struct WindowGeometry {
    position: Option<[f32; 2]>,
    size: [f32; 2],
}

const SETTINGS_DEBOUNCE: Duration = Duration::from_millis(350);
const GEOMETRY_DEBOUNCE: Duration = Duration::from_millis(650);

#[derive(Clone, Debug)]
struct ActorIdentity {
    key: String,
    pilot: String,
    ship: Option<String>,
    is_npc: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ThreatItemKind {
    Weapon,
    Module,
}

#[derive(Clone, Debug)]
struct ThreatItem {
    name: String,
    class_name: String,
    note: Option<String>,
    kind: ThreatItemKind,
    neutralizer: Option<NeutralizerCounter>,
}

fn module_key(name: &str) -> String {
    canonical_type_name(name).unwrap_or(name).trim().to_lowercase()
}

impl ThreatItem {
    fn same_item(&self, other: &Self) -> bool {
        self.kind == other.kind && module_key(&self.name) == module_key(&other.name)
    }

    fn merge_details(&mut self, other: Self) {
        if self.class_name.is_empty() { self.class_name = other.class_name; }
        if self.note.is_none() { self.note = other.note; }
        if self.neutralizer.is_none() { self.neutralizer = other.neutralizer; }
    }

    fn display_name(&self) -> String {
        match self.neutralizer.as_ref().and_then(NeutralizerCounter::estimated_count) {
            Some(count) => format!("≈{count}× {}", self.name),
            None => self.name.clone(),
        }
    }
}

#[derive(Clone, Debug)]
struct NeutralizerActivation {
    module_key: String,
    timestamp_ms: i64,
}

#[derive(Clone, Debug)]
struct AttackerSummary {
    key: String,
    pilot: String,
    ship: Option<String>,
    is_npc: bool,
    last_seen: Instant,
    priority_order: u64,
    items: Vec<ThreatItem>,
}

impl AttackerSummary {
    fn display_name(&self) -> String {
        match &self.ship {
            Some(ship) if !ship.is_empty() => format!("{} — {}", ship, self.pilot),
            _ => self.pilot.clone(),
        }
    }

    fn add_item(&mut self, item: ThreatItem) {
        if let Some(existing) = self.items.iter_mut().find(|existing| existing.same_item(&item)) {
            existing.merge_details(item);
        } else {
            self.items.push(item);
        }

        self.items.sort_by(|a, b| {
            kind_rank(a.kind)
                .cmp(&kind_rank(b.kind))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
    }

    fn record_neutralizers(&mut self, mut activations: Vec<NeutralizerActivation>) {
        // A read batch can include many cycles. Retain all activation times
        // until they reach the live counter, including equal timestamps.
        activations.sort_by_key(|event| event.timestamp_ms);
        for activation in activations {
            if let Some(tracker) = self.items.iter_mut()
                .find(|item| item.kind == ThreatItemKind::Module && module_key(&item.name) == activation.module_key)
                .and_then(|item| item.neutralizer.as_mut())
            {
                tracker.observe(activation.timestamp_ms);
            }
        }
    }
}

struct DamageHit {
    ship: Option<String>,
    timestamp_ms: i64,
    amount: f64,
}

#[derive(Default)]
struct AttackerAccumulator {
    key: String,
    pilot: String,
    ship: Option<String>,
    is_npc: bool,
    items: Vec<ThreatItem>,
    neut_activations: Vec<NeutralizerActivation>,
    damage_hits: Vec<DamageHit>,
    ship_changed: bool,
}

impl AttackerAccumulator {
    fn from_identity(identity: &ActorIdentity) -> Self {
        Self {
            key: identity.key.clone(),
            pilot: identity.pilot.clone(),
            ship: identity.ship.clone(),
            is_npc: identity.is_npc,
            ..Default::default()
        }
    }

    fn add_item(&mut self, item: ThreatItem) {
        if let Some(existing) = self.items.iter_mut().find(|existing| existing.same_item(&item)) {
            existing.merge_details(item);
        } else {
            self.items.push(item);
        }
    }

    fn observe_ship(&mut self, ship: Option<String>) {
        if let Some(ship) = ship {
            if self.ship.as_ref().is_some_and(|old| old.to_lowercase() != ship.to_lowercase()) {
                // A new hull is a new fit, even if the same pilot changes
                // ships within a single file-read batch.
                self.items.clear();
                self.neut_activations.clear();
                self.ship_changed = true;
            }
            self.ship = Some(ship);
        }
    }

    fn into_summary(self, now: Instant) -> AttackerSummary {
        let mut items = self.items;
        items.sort_by(|a, b| {
            kind_rank(a.kind)
                .cmp(&kind_rank(b.kind))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        let mut summary = AttackerSummary {
            key: self.key,
            pilot: self.pilot,
            ship: self.ship,
            is_npc: self.is_npc,
            last_seen: now,
            priority_order: 0,
            items,
        };
        summary.record_neutralizers(self.neut_activations);
        summary
    }
}

struct LogTail {
    path: PathBuf,
    offset: u64,
    pending: Vec<u8>,
    encoding: LogEncoding,
    listener: Option<String>,
    skip_initial_byte: bool,
    encoding_pending: bool,
    expected_character: Option<String>,
}

impl LogTail {
    fn open_at_end(path: PathBuf) -> io::Result<Self> {
        Self::open(path, None, None)
    }

    fn open(path: PathBuf, expected_character: Option<&str>, replay_since_ms: Option<i64>) -> io::Result<Self> {
        let mut file = File::open(&path)?;
        let header = read_header(&mut file)?;
        if let Some(expected) = expected_character {
            if !header.listener.as_deref().is_some_and(|listener| same_character(listener, expected)) {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "Gamelog listener does not match the character profile"));
            }
        }
        let end = file.seek(SeekFrom::End(0))?;
        // Never replay pre-launch combat. For a newly created session with a
        // confirmed post-launch timestamp, read its initial volleys too: they
        // may have arrived during the 15-second discovery interval.
        let replay_new_session = replay_since_ms.is_some_and(|launch|
            header.started_ms.is_some_and(|started| started >= launch));
        let offset = if replay_new_session { 0 } else { end };
        let encoding = header.encoding;
        let skip_initial_byte = encoding != LogEncoding::Utf8 && offset % 2 != 0;
        Ok(Self {
            path, offset, pending: Vec::new(), encoding, listener: header.listener,
            skip_initial_byte, encoding_pending: end == 0,
            expected_character: expected_character.map(str::to_owned),
        })
    }

    fn read_new_complete_lines(&mut self) -> io::Result<Option<String>> {
        let mut file = File::open(&self.path)?;
        let current_len = file.metadata()?.len();

        // If EVE truncates/recreates the file, start at its new end rather
        // than replaying anything already present in the replacement file.
        if current_len < self.offset {
            let replacement = Self::open(self.path.clone(), self.expected_character.as_deref(), None)?;
            *self = replacement;
            return Ok(None);
        }

        file.seek(SeekFrom::Start(self.offset))?;
        let mut appended = Vec::new();
        file.read_to_end(&mut appended)?;
        self.offset = self.offset.saturating_add(appended.len() as u64);

        if appended.is_empty() {
            return Ok(None);
        }

        if self.skip_initial_byte {
            appended.remove(0);
            self.skip_initial_byte = false;
        }
        self.pending.extend_from_slice(&appended);
        if self.encoding_pending {
            if self.pending.len() < 4 { return Ok(None); }
            self.encoding = LogEncoding::detect(&self.pending);
            self.encoding_pending = false;
        }
        let Some(end) = self.encoding.complete_line_end(&self.pending) else {
            return Ok(None);
        };

        let remainder = self.pending.split_off(end);
        let complete = std::mem::replace(&mut self.pending, remainder);
        let text = self.encoding.decode(&complete);

        if text.trim().is_empty() {
            Ok(None)
        } else {
            Ok(Some(text))
        }
    }
}

const HOTKEY_CONFIRM_TIMEOUT: Duration = Duration::from_secs(3);

struct PendingHotkey {
    candidate: HotkeyConfig,
    previous_available: bool,
    started: Instant,
}

pub struct EveLogApp {
    settings_store: SettingsStore,
    log_directory: Option<PathBuf>,
    default_log_directories: Vec<PathBuf>,
    sort_by_damage: bool,
    hide_npc: bool,
    hotkey: HotkeyConfig,
    hotkey_editor: Option<String>,
    recording_hotkey: bool,
    pending_hotkey: Option<PendingHotkey>,
    hotkey_notice: Option<String>,
    focus_only: bool,
    focus_tracker: FocusTracker,
    native_visibility: NativeVisibility,
    #[cfg(target_os = "windows")]
    windows_window: crate::windows_window::WindowsWindow,
    #[cfg(target_os = "windows")]
    windows_startup_area: Option<crate::windows_window::PixelRect>,
    show_outgoing: bool,
    outgoing_newest_left: bool,
    outgoing_hit_palette: HitPalette,
    outgoing: OutgoingMonitor,
    outgoing_window: OutgoingWindow,
    discovery: LogDiscovery,
    monitored_paths: HashSet<PathBuf>,
    launch_ms: i64,
    tail: Option<LogTail>,
    attackers: Vec<AttackerSummary>,
    damage_session: DamageSession,
    player_damage_session: DamageSession,
    damage_reset_seconds: u64,
    error: Option<String>,
    stale_window_minutes: f32,
    always_on_top: bool,
    semi_transparent: bool,
    transparency_percent: u8,
    next_priority_order: u64,
    last_poll: Instant,
    apply_startup_window_settings: bool,
    overlay_mode: OverlayMode,
    settings_height: SettingsHeight,
    global_shortcut: Option<SharedShortcut>,
    geometry_settle_until: Option<Instant>,
    window_position: Option<[f32; 2]>,
    windows_client_position: Option<[i32; 2]>,
    macos_client_position: Option<[f32; 2]>,
    #[cfg(target_os = "macos")]
    macos_anchor: crate::macos_geometry::ContentAnchor,
    window_size: [f32; 2],
    last_observed_geometry: Option<WindowGeometry>,
    pending_geometry: Option<WindowGeometry>,
    geometry_dirty_since: Option<Instant>,
    settings_dirty_since: Option<Instant>,
    base_style: Option<egui::Style>,
    applied_ui_scale: Option<f32>,
}

impl Default for EveLogApp {
    fn default() -> Self {
        Self::new(AppSettings::default())
    }
}

impl EveLogApp {
    pub fn new(settings: AppSettings) -> Self {
        Self::new_with_store(settings, SettingsStore::disabled(), utc_now_millis())
    }

    pub fn new_with_store(settings: AppSettings, settings_store: SettingsStore, launch_ms: i64) -> Self {
        let settings = settings.normalized();
        let now = Instant::now();
        let mut overlay_mode = OverlayMode::editing(now);
        overlay_mode.set_auto_overlay(settings.auto_overlay, now);
        Self {
            settings_store,
            log_directory: settings.log_directory,
            default_log_directories: default_log_directories(),
            sort_by_damage: settings.sort_by_damage,
            hide_npc: settings.hide_npc,
            hotkey: settings.hotkey,
            hotkey_editor: None,
            recording_hotkey: false,
            pending_hotkey: None,
            hotkey_notice: None,
            focus_only: settings.focus_only,
            focus_tracker: FocusTracker::default(),
            native_visibility: NativeVisibility::default(),
            #[cfg(target_os = "windows")]
            windows_window: crate::windows_window::WindowsWindow::default(),
            #[cfg(target_os = "windows")]
            windows_startup_area: None,
            show_outgoing: settings.show_outgoing,
            outgoing_newest_left: settings.outgoing_newest_left,
            outgoing_hit_palette: settings.outgoing_hit_palette,
            outgoing: OutgoingMonitor::default(),
            outgoing_window: OutgoingWindow::new(settings.outgoing_window),
            discovery: LogDiscovery::default(),
            monitored_paths: HashSet::new(),
            launch_ms,
            tail: None,
            attackers: Vec::new(),
            damage_session: DamageSession::default(),
            player_damage_session: DamageSession::default(),
            damage_reset_seconds: settings.damage_reset_seconds,
            error: None,
            stale_window_minutes: settings.stale_window_minutes,
            always_on_top: settings.always_on_top,
            semi_transparent: settings.semi_transparent,
            transparency_percent: settings.transparency_percent,
            next_priority_order: 0,
            last_poll: Instant::now(),
            apply_startup_window_settings: true,
            overlay_mode,
            settings_height: SettingsHeight::default(),
            global_shortcut: None,
            geometry_settle_until: None,
            window_position: settings.window_position,
            windows_client_position: settings.windows_client_position,
            macos_client_position: settings.macos_client_position,
            #[cfg(target_os = "macos")]
            macos_anchor: crate::macos_geometry::ContentAnchor::from_saved(settings.macos_client_position, now),
            window_size: settings.window_size,
            last_observed_geometry: None,
            pending_geometry: None,
            geometry_dirty_since: None,
            settings_dirty_since: None,
            base_style: None,
            applied_ui_scale: None,
        }
    }

    #[cfg(target_os = "windows")]
    pub fn set_windows_startup_area(&mut self, area: Option<crate::windows_window::PixelRect>) {
        self.windows_startup_area = area;
    }

    /// Avoid the unnecessary SW_RESTORE animation when the Windows overlay
    /// was merely cloaked, or already visible.
    fn restore_if_minimized(&self, ctx: &egui::Context) {
        #[cfg(target_os = "windows")]
        if !self.windows_window.is_minimized() { return; }
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    }

    /// Called only by the native app creator, on the window event-loop thread.
    pub fn enable_global_shortcut(&mut self) {
        self.global_shortcut = Some(SharedShortcut::new(self.hotkey));
    }

    fn global_shortcut_available(&self) -> bool {
        self.global_shortcut.as_ref().is_some_and(SharedShortcut::is_available)
    }

    fn apply_window_level(&self, ctx: &egui::Context) {
        // Overlay is always floating; the saved toggle governs edit mode.
        let level = if !self.overlay_mode.is_editing() || self.always_on_top {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
    }

    fn apply_window_mode(&mut self, ctx: &egui::Context) {
        let editing = self.overlay_mode.is_editing();
        #[cfg(target_os = "macos")]
        self.macos_anchor.begin_from_viewport(ctx);
        // Restore native mouse input before restoring the title bar or
        // requesting focus. The hotkey still works when mouse input is off.
        if editing {
            ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(false));
        }
        let geometry = self.last_observed_geometry.unwrap_or(WindowGeometry {
            position: self.window_position,
            size: self.window_size,
        });
        #[cfg(target_os = "windows")]
        {
            let scale = ctx.pixels_per_point();
            self.windows_window.begin_transition(Some([
                (geometry.size[0] * scale).round() as i32,
                (geometry.size[1] * scale).round() as i32,
            ]));
        }
        // Decorations may alter native frame metrics. Preserve the client
        // size and restore its screen origin on Windows and macOS. Other
        // platforms retain the previous outer position (if supported).
        ctx.send_viewport_cmd(egui::ViewportCommand::Resizable(true));
        if !editing {
            self.settings_height.reset();
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(
                egui::vec2(MIN_WINDOW_SIZE[0], MIN_WINDOW_SIZE[1])
            ));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(editing));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(geometry.size[0], geometry.size[1])));
        // Windows preserves the physical client origin after native style
        // changes, avoiding title/invisible-border offsets and DPI drift.
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        if let Some([x, y]) = geometry.position {
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, y)));
        }
        if !editing {
            ctx.send_viewport_cmd(egui::ViewportCommand::Resizable(false));
        } else {
            self.restore_if_minimized(ctx);
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        #[cfg(target_os = "macos")]
        self.macos_anchor.place_for_mode(ctx, editing);
        self.apply_window_level(ctx);
        if !editing {
            // Apply after decoration/resizability changes. Native hit testing,
            // not background alpha or synthetic clicks, lets clicks and wheel
            // events reach the application underneath this overlay.
            let passthrough = self.overlay_mode.mouse_passthrough(self.global_shortcut_available());
            ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(passthrough));
        }
        self.geometry_settle_until = Some(Instant::now() + Duration::from_millis(300));
        ctx.request_repaint();
    }

    fn begin_hotkey_change(&mut self, candidate: HotkeyConfig, now: Instant) {
        self.recording_hotkey = false;
        self.hotkey_editor = None;
        self.hotkey_notice = None;
        self.overlay_mode.activity(now);
        if candidate == self.hotkey { return; }
        let previous_available = self.global_shortcut_available();
        // Release this instance's old registration before installing a new
        // one. Other instances in that group can take over independently.
        drop(self.global_shortcut.take());
        self.global_shortcut = Some(SharedShortcut::new(candidate));
        if self.global_shortcut_available() || !hotkey::native_supported() {
            self.hotkey = candidate;
            self.save_settings_now();
        } else {
            // A relay owner may need a heartbeat to confirm the new combo.
            // Keep the old persisted setting until this transaction finishes.
            self.pending_hotkey = Some(PendingHotkey { candidate, previous_available, started: now });
        }
    }

    fn finish_pending_hotkey(&mut self, now: Instant) {
        let Some(pending) = self.pending_hotkey.as_ref() else { return; };
        let available = self.global_shortcut_available();
        if !available && now.saturating_duration_since(pending.started) < HOTKEY_CONFIRM_TIMEOUT {
            self.overlay_mode.activity(now);
            return;
        }
        let pending = self.pending_hotkey.take().expect("pending shortcut");
        if available || !pending.previous_available {
            self.hotkey = pending.candidate;
            self.save_settings_now();
            if !available {
                self.hotkey_notice = Some("Global shortcut unavailable; double-click to reopen settings.".into());
            }
        } else {
            drop(self.global_shortcut.take());
            self.global_shortcut = Some(SharedShortcut::new(self.hotkey));
            self.hotkey_notice = Some(format!("{} unavailable; kept {}.", pending.candidate.label(), self.hotkey.label()));
        }
        self.overlay_mode.activity(now);
    }

    fn handle_edit_shortcut(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let was_available = self.global_shortcut_available();
        let global_pressed = self.global_shortcut.as_mut().is_some_and(|shortcut| shortcut.poll(now));
        if self.pending_hotkey.is_some() {
            self.finish_pending_hotkey(now);
            return;
        }
        if self.recording_hotkey {
            let event = ctx.input(|input| input.events.iter().find(|event|
                matches!(event, egui::Event::Key { pressed: true, repeat: false, .. })).cloned());
            if let Some(event) = event {
                self.overlay_mode.activity(now);
                if matches!(&event, egui::Event::Key { key: egui::Key::Escape, .. }) {
                    self.recording_hotkey = false;
                    self.hotkey_notice = None;
                } else if let Some(config) = HotkeyConfig::from_event(&event) {
                    self.hotkey_editor = Some(config.label());
                    self.recording_hotkey = false;
                    self.hotkey_notice = None;
                } else {
                    self.hotkey_notice = Some("Press a modifier + key, or F1–F12. Esc cancels.".into());
                }
            }
            return;
        }
        let available = self.global_shortcut_available();
        if was_available != available && !self.overlay_mode.is_editing() {
            // Recover mouse input if the shortcut owner disappears; enable
            // passthrough again once another owner confirms availability.
            ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(
                self.overlay_mode.mouse_passthrough(available)
            ));
            ctx.request_repaint();
        }
        let local_pressed = self.hotkey_editor.is_none() && ctx.input(|input|
            input.events.iter().any(|event| local_shortcut_pressed(event, self.hotkey)));
        // Double-click remains a fallback when registration failed or the
        // platform does not honor mouse passthrough. If native passthrough is
        // active, this overlay receives no click and the global shortcut opens it.
        let double_clicked = !self.overlay_mode.is_editing() && ctx.input(|input| {
            input.pointer.button_double_clicked(egui::PointerButton::Primary)
        });
        if global_pressed || local_pressed || double_clicked {
            let switched = self.overlay_mode.open_settings(Instant::now());
            if switched {
                self.apply_window_mode(ctx);
            } else {
                self.restore_if_minimized(ctx);
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                ctx.request_repaint();
            }
        }
    }

    fn current_settings(&self) -> AppSettings {
        AppSettings {
            sort_by_damage: self.sort_by_damage,
            hide_npc: self.hide_npc,
            hotkey: self.hotkey,
            focus_only: self.focus_only,
            auto_overlay: self.overlay_mode.auto_overlay(),
            show_outgoing: self.show_outgoing,
            outgoing_newest_left: self.outgoing_newest_left,
            outgoing_hit_palette: self.outgoing_hit_palette,
            outgoing_window: self.outgoing_window.settings(),
            log_directory: self.log_directory.clone(),
            always_on_top: self.always_on_top,
            semi_transparent: self.semi_transparent,
            transparency_percent: self.transparency_percent,
            stale_window_minutes: self.stale_window_minutes,
            damage_reset_seconds: self.damage_reset_seconds,
            window_position: self.window_position,
            windows_client_position: self.windows_client_position,
            macos_client_position: self.macos_client_position,
            window_size: self.window_size,
        }
    }

    fn save_settings_now(&mut self) {
        self.settings_dirty_since = None;
        if let Err(error) = self.settings_store.save(&self.current_settings()) {
            eprintln!("Could not save EVE Weapon Intel settings: {error}");
        }
    }

    fn background_alpha(&self) -> u8 {
        background_alpha(self.semi_transparent, self.transparency_percent)
    }

    fn panel_alpha(&self) -> u8 {
        let alpha = self.background_alpha();
        if cfg!(target_os = "windows")
            && (self.overlay_mode.is_editing() || !self.global_shortcut_available())
        {
            // Preserve a hit-test surface on Windows layered windows while
            // editing or when double-click is the only recovery mechanism.
            // Fully transparent, click-through overlays still use alpha 0.
            alpha.max(1)
        } else {
            alpha
        }
    }

    /// Focus-only hiding temporarily overrides the effective background
    /// alpha, even if the user's transparency checkbox is disabled.
    fn effective_panel_alpha(&self, hidden: bool) -> u8 {
        if hidden {
            background_alpha(true, MAX_TRANSPARENCY_PERCENT)
        } else {
            self.panel_alpha()
        }
    }

    fn show_outgoing_window(&mut self, ctx: &egui::Context, hidden: bool) {
        // On Windows retain the child while focus-filtered, otherwise
        // closing/recreating it causes DWM minimize/open animations.
        if !self.show_outgoing || (hidden && !cfg!(target_os = "windows")) {
            // Omitting the child viewport removes its native window entirely;
            // the root remains mapped and can recreate it on focus return.
            self.outgoing_window.suspend();
            return;
        }
        let editing = self.overlay_mode.is_editing();
        let appearance = WindowAppearance {
            editing,
            always_on_top: self.always_on_top,
            passthrough: self.overlay_mode.mouse_passthrough(self.global_shortcut_available()),
            alpha: self.effective_panel_alpha(hidden),
            hidden,
            newest_left: self.outgoing_newest_left,
            hit_palette: self.outgoing_hit_palette,
            hotkey: self.hotkey,
        };
        let title = self.settings_store.character().map_or_else(
            || "Outgoing".to_owned(), |name| format!("Outgoing — {name}"));
        let result = self.outgoing_window.show(ctx, &self.outgoing, appearance, &title);
        let now = Instant::now();
        if result.geometry_changed {
            // Persist only after actual geometry changes, like the existing
            // settings; the same activity resets the shared idle timer.
            self.mark_settings_dirty();
        }
        if result.interacting {
            self.overlay_mode.activity(now);
        }
        if result.open_settings && self.overlay_mode.open_settings(now) {
            self.apply_window_mode(ctx);
        }
        if result.close_requested {
            self.show_outgoing = false;
            self.outgoing_window.suspend();
            self.overlay_mode.activity(now);
            self.save_settings_now();
        }
    }

    fn focus_character(&self) -> Option<&str> {
        self.settings_store.character().or_else(||
            self.tail.as_ref().and_then(|tail| tail.listener.as_deref()))
    }

    fn poll_focus(&mut self) {
        let character = self.focus_character().map(str::to_owned);
        self.focus_tracker.update(Instant::now(), self.focus_only, character.as_deref());
    }

    fn draw_focus_and_hotkey_controls(&mut self, ui: &mut egui::Ui, density: UiDensity) {
        ui.horizontal_wrapped(|ui| {
            let mut auto_overlay = self.overlay_mode.auto_overlay();
            if ui.checkbox(&mut auto_overlay, "Auto overlay")
                .on_hover_text("Enter the borderless overlay after 7 seconds of inactivity").changed() {
                self.overlay_mode.set_auto_overlay(auto_overlay, Instant::now());
                self.save_settings_now();
            }
            if ui.checkbox(&mut self.show_outgoing, "Outgoing")
                .on_hover_text("Show a separate window with your last seven turret shots and five neutralizations").changed() {
                self.overlay_mode.activity(Instant::now());
                self.save_settings_now();
            }
            let newest_label = if density.compact { "New left" } else { "Newest on left" };
            if ui.checkbox(&mut self.outgoing_newest_left, newest_label)
                .on_hover_text("On: newest hits and neutralizations appear on the left. Off: newest on the right.").changed() {
                self.overlay_mode.activity(Instant::now());
                self.save_settings_now();
            }
            let label = if density.compact { "Focus only" } else { "Only active EVE" };
            if ui.checkbox(&mut self.focus_only, label)
                .on_hover_text("Show the overlay only when the game window of this character has focus").changed() {
                self.focus_tracker.invalidate();
                self.poll_focus();
                self.overlay_mode.activity(Instant::now());
                self.save_settings_now();
            }
            if self.pending_hotkey.is_none() && self.hotkey_editor.is_none() {
                if ui.button(format!("{}: {}", if density.compact { "Key" } else { "Hotkey" }, self.hotkey.label()))
                    .on_hover_text("Change the shortcut that opens settings").clicked() {
                    self.hotkey_editor = Some(self.hotkey.label());
                    self.hotkey_notice = None;
                    self.overlay_mode.activity(Instant::now());
                }
            }
        });

        // A separate wrapped row fits even the narrow settings window. The
        // swatches match the actual outgoing hit colors, from worst to best.
        ui.horizontal_wrapped(|ui| {
            ui.label("Hit colors");
            let previous = self.outgoing_hit_palette;
            let response = egui::ComboBox::from_id_salt("outgoing_hit_palette")
                .selected_text(previous.label())
                .width(density.points(92.0))
                .show_ui(ui, |ui| {
                    for palette in HitPalette::ALL {
                        ui.selectable_value(&mut self.outgoing_hit_palette, palette, palette.label());
                    }
                }).response;
            if response.clicked() || self.outgoing_hit_palette != previous {
                self.overlay_mode.activity(Instant::now());
            }
            if self.outgoing_hit_palette != previous {
                self.save_settings_now();
            }
            self.outgoing_hit_palette.draw_preview(ui, density.points(10.0));
        });

        if let Some(pending) = &self.pending_hotkey {
            ui.label(format!("Checking {}…", pending.candidate.label()));
        } else if self.recording_hotkey {
            ui.horizontal_wrapped(|ui| {
                ui.label("Press shortcut (Esc cancels)");
                if ui.button("Cancel").clicked() {
                    self.recording_hotkey = false;
                    self.hotkey_notice = None;
                    self.overlay_mode.activity(Instant::now());
                }
            });
        } else if self.hotkey_editor.is_some() {
            let mut apply = false;
            let mut cancel = false;
            let mut record = false;
            ui.horizontal_wrapped(|ui| {
                if let Some(editor) = self.hotkey_editor.as_mut() {
                    if ui.add(egui::TextEdit::singleline(editor)
                        .desired_width(density.points(145.0).max(85.0))
                        .hint_text("Ctrl+Alt+F5")).changed() {
                        self.overlay_mode.activity(Instant::now());
                        self.hotkey_notice = None;
                    }
                }
                apply = ui.button("Apply").clicked();
                record = ui.button("Record").on_hover_text("Press the desired key combination").clicked();
                cancel = ui.button("Cancel").clicked();
            });
            if cancel {
                self.hotkey_editor = None;
                self.hotkey_notice = None;
                self.overlay_mode.activity(Instant::now());
            } else if record {
                self.recording_hotkey = true;
                self.hotkey_notice = None;
                self.overlay_mode.activity(Instant::now());
            } else if apply {
                match HotkeyConfig::parse(self.hotkey_editor.as_deref().unwrap_or_default()) {
                    Ok(candidate) => self.begin_hotkey_change(candidate, Instant::now()),
                    Err(error) => {
                        self.hotkey_notice = Some(error);
                        self.overlay_mode.activity(Instant::now());
                    }
                }
            }
        }
        if let Some(notice) = &self.hotkey_notice {
            ui.add(egui::Label::new(RichText::new(notice).small().color(Color32::from_rgb(206, 181, 112))).wrap());
        } else if self.pending_hotkey.is_none() && !self.global_shortcut_available() && !self.focus_only {
            ui.add(egui::Label::new(RichText::new("Global hotkey unavailable; double-click to edit.").small().color(Color32::from_rgb(206, 181, 112))).wrap());
        }
        if self.focus_only {
            let warning = match self.focus_tracker.status() {
                FocusStatus::NoCharacter => Some("Select a Gamelog with a Listener header."),
                FocusStatus::Unsupported => Some("Focus filter paused: Wayland is unsupported."),
                FocusStatus::PermissionRequired => Some("Focus filter paused: allow Screen Recording to read window titles."),
                _ if !self.global_shortcut_available() => Some("Focus filter paused: global hotkey unavailable."),
                FocusStatus::Unavailable => Some("Active window not detected."),
                _ => None,
            };
            if let Some(warning) = warning {
                ui.add(egui::Label::new(RichText::new(warning).small().color(Color32::from_rgb(206, 181, 112))).wrap());
            }
            #[cfg(target_os = "macos")]
            if self.focus_tracker.status() == FocusStatus::PermissionRequired && ui.button("Allow window titles").clicked() {
                let _ = focus::request_permission();
                self.focus_tracker.invalidate();
                self.overlay_mode.activity(Instant::now());
            }
        }
    }

    fn draw_transparency_controls(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        density: UiDensity,
    ) {
        ui.horizontal_wrapped(|ui| {
            let label = if density.compact { "Transparent" } else { "Semi-transparent" };
            if ui.checkbox(&mut self.semi_transparent, label)
                .on_hover_text("Semi-transparent window").changed() {
                self.overlay_mode.activity(Instant::now());
                self.save_settings_now();
                ctx.request_repaint();
            }

            ui.spacing_mut().slider_width = density.points(64.0).max(36.0);
            let slider = egui::Slider::new(
                &mut self.transparency_percent,
                0..=MAX_TRANSPARENCY_PERCENT,
            ).suffix("%");
            let response = ui.add_enabled(self.semi_transparent, slider)
                .on_hover_text("Background transparency: 0% opaque, 100% fully transparent");
            if response.changed() {
                self.mark_settings_dirty();
                ctx.request_repaint();
            }
        });
    }

    fn mark_settings_dirty(&mut self) {
        let now = Instant::now();
        self.settings_dirty_since = Some(now);
        self.overlay_mode.activity(now);
    }

    fn track_window_geometry(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "windows")]
        if self.windows_window.is_minimized() { return; }
        // Run placement verification even inside the usual geometry-settle
        // interval. Do not treat programmatic frame corrections as user moves.
        #[cfg(target_os = "macos")]
        {
            if ctx.input(|input| input.viewport().minimized == Some(true)) { return; }
            if self.macos_anchor.update(ctx, self.overlay_mode.is_editing()) { return; }
        }
        let now = Instant::now();
        // Ignore transient native rectangles during a decoration change. Once
        // settled, any real user movement or resize is still detected.
        if self.geometry_settle_until.is_some_and(|until| now < until) {
            return;
        }
        self.geometry_settle_until = None;
        let (outer_rect, inner_rect) =
            ctx.input(|input| (input.viewport().outer_rect, input.viewport().inner_rect));

        // Some compositors expose the drawable size but not the absolute
        // window position. Preserve the size even on those platforms.
        let rect = inner_rect.unwrap_or_else(|| ctx.screen_rect());
        let mut size = [rect.width(), rect.height()];
        if !size.iter().all(|value| value.is_finite() && *value > 0.0) {
            return;
        }
        let outer_position = outer_rect
            .map(|rect| [rect.min.x, rect.min.y])
            .filter(|value| value.iter().all(|coordinate| coordinate.is_finite()));
        #[cfg(not(target_os = "macos"))]
        let position = outer_position;
        #[cfg(target_os = "macos")]
        let position = inner_rect
            .map(|rect| [rect.min.x, rect.min.y])
            .filter(|value| value.iter().all(|coordinate| coordinate.is_finite()));
        #[cfg(target_os = "windows")]
        let position = self.windows_window.origin().map(|[x, y]| [x as f32, y as f32])
            .or(position);
        if self.overlay_mode.is_editing() {
            size[1] = self.settings_height.logical_height(size[1]);
        }
        let geometry = WindowGeometry { position, size };
        #[cfg(target_os = "windows")]
        if self.last_observed_geometry.is_none() {
            if let Some(origin) = self.windows_window.origin() {
                // Commit first centered/migrated/recovered placement once.
                // No periodic settings writes and no change to the user's
                // compact height just because the settings panel expanded.
                if self.windows_client_position != Some(origin) {
                    self.windows_client_position = Some(origin);
                    self.save_settings_now();
                }
            }
        }
        #[cfg(target_os = "macos")]
        if self.last_observed_geometry.is_none() || self.macos_client_position.is_none() {
            if let Some(position) = position {
                if self.macos_client_position != Some(position) {
                    // Migrate old outer-only positions after the first actual
                    // placement; retain the old field for older releases.
                    self.macos_client_position = Some(position);
                    self.window_position = outer_position.or(self.window_position);
                    self.save_settings_now();
                }
            }
        }
        self.observe_window_geometry(geometry, now);

        if self
            .geometry_dirty_since
            .map(|since| since.elapsed() >= GEOMETRY_DEBOUNCE)
            .unwrap_or(false)
        {
            if let Some(geometry) = self.pending_geometry.take() {
                self.remember_geometry(geometry);
                self.geometry_dirty_since = None;
                self.save_settings_now();
            }
        }
    }

    fn observe_window_geometry(&mut self, mut geometry: WindowGeometry, now: Instant) {
        if let Some(previous) = self.last_observed_geometry {
            // Some window systems temporarily omit the position. Keep the
            // last known location instead of invalidating the move baseline.
            geometry.position = geometry.position.or(previous.position);
            if !geometry_approximately_equal(geometry, previous) {
                self.pending_geometry = Some(geometry);
                self.geometry_dirty_since = Some(now);
                self.overlay_mode.activity(now);
                self.last_observed_geometry = Some(geometry);
            } else if previous.position.is_none() && geometry.position.is_some() {
                // A position may first become available after window creation.
                self.last_observed_geometry = Some(WindowGeometry {
                    position: geometry.position,
                    size: previous.size,
                });
            }
        } else {
            self.last_observed_geometry = Some(geometry);
        }
    }

    fn remember_geometry(&mut self, geometry: WindowGeometry) {
        if let Some(position) = geometry.position {
            #[cfg(not(target_os = "macos"))]
            { self.window_position = Some(position); }
            #[cfg(target_os = "macos")]
            {
                self.macos_client_position = Some(position);
                self.window_position = self.macos_anchor.last_outer().or(self.window_position);
            }
            #[cfg(target_os = "windows")]
            if self.windows_window.origin().is_some() {
                self.windows_client_position = Some([position[0].round() as i32, position[1].round() as i32]);
            }
        }
        self.window_size = normalize_window_size(geometry.size);
    }

    fn update_ui_density(&mut self, ctx: &egui::Context) -> UiDensity {
        let rect = ctx.screen_rect();
        let density = UiDensity::from_size([rect.width(), rect.height()]);
        if self.applied_ui_scale != Some(density.scale) {
            // Capture the dark-theme style once; scaling a previously scaled
            // style would cause the text to shrink on every repaint.
            let base = self.base_style.get_or_insert_with(|| (*ctx.style()).clone());
            ctx.set_style(scaled_style(base, density));
            self.applied_ui_scale = Some(density.scale);
        }
        density
    }

    fn flush_debounced_settings(&mut self) {
        if self
            .settings_dirty_since
            .map(|since| since.elapsed() >= SETTINGS_DEBOUNCE)
            .unwrap_or(false)
        {
            self.save_settings_now();
        }
    }

    fn choose_log(&mut self) {
        self.overlay_mode.activity(Instant::now());
        let mut dialog = rfd::FileDialog::new()
            .set_title("Select the active EVE Online Gamelog")
            .add_filter("EVE Gamelog", &["txt", "log"]);
        if let Some(directory) = self.log_directory.as_ref()
            .or_else(|| self.default_log_directories.iter().find(|p| p.is_dir())) {
            dialog = dialog.set_directory(directory.clone());
        }
        if let Some(path) = dialog.pick_file() {
            self.select_log_file(path);
        }
        // Native file dialogs block the UI; do not time out while choosing
        // a log, even if the user spends several minutes in the dialog.
        self.overlay_mode.activity(Instant::now());
    }

    fn select_log_file(&mut self, path: PathBuf) {
        let path = std::path::absolute(&path).unwrap_or(path);
        if let Some(directory) = path.parent().map(std::path::Path::to_path_buf) {
            let directory_changed = self.log_directory.as_ref() != Some(&directory);
            if directory_changed {
                self.log_directory = Some(directory);
                self.save_settings_now();
            }
            if self.settings_store.character().is_some() {
                // In a named profile any selected Gamelog sets the search
                // directory. The actual monitored file must match this pilot.
                if directory_changed {
                    self.clear_monitoring();
                }
                self.error = None;
                self.discovery.reset();
                self.poll_discovery();
                return;
            }
        }
        self.start_monitoring(path);
    }

    fn clear_monitoring(&mut self) {
        self.tail = None;
        self.attackers.clear();
        self.damage_session.clear();
        self.player_damage_session.clear();
        self.outgoing.clear();
        self.next_priority_order = 0;
        self.error = None;
    }

    fn install_tail(&mut self, tail: LogTail) {
        self.clear_monitoring();
        self.monitored_paths.insert(tail.path.clone());
        self.tail = Some(tail);
        self.last_poll = Instant::now();
    }

    fn start_monitoring(&mut self, path: PathBuf) {
        match LogTail::open_at_end(path) {
            Ok(tail) => self.install_tail(tail),
            Err(error) => {
                self.clear_monitoring();
                self.error = Some(format!("Could not open log: {error}"));
            }
        }
    }

    fn poll_discovery(&mut self) {
        let Some(character) = self.settings_store.character() else {
            return;
        };
        let allow_missing = self.log_directory.is_none();
        let directories = self.log_directory.as_ref().map(std::slice::from_ref)
            .unwrap_or(self.default_log_directories.as_slice());
        if directories.is_empty() { return; }
        let current = self.tail.as_ref().map(|tail| tail.path.as_path());
        let result = self.discovery.poll(Instant::now(), directories, allow_missing, character, current);
        match result {
            Some(Ok(Some(path))) => {
                if self.tail.as_ref().is_some_and(|tail|
                    tail.path == path || !is_newer_than(&path, &tail.path)) {
                    return;
                }
                let replay_since = (!self.monitored_paths.contains(&path)).then_some(self.launch_ms);
                match LogTail::open(path, Some(character), replay_since) {
                    Ok(tail) => self.install_tail(tail),
                    Err(error) if self.tail.is_none() => self.error = Some(format!("Could not open character log: {error}")),
                    Err(error) => eprintln!("Could not switch character log: {error}"),
                }
            }
            Some(Ok(None)) if self.tail.is_none() => self.error = None,
            Some(Err(error)) if self.tail.is_none() => self.error = Some(format!("Could not search log directory: {error}")),
            Some(Err(error)) => eprintln!("Could not search log directory: {error}"),
            _ => {}
        }
    }

    fn poll_log(&mut self) {
        if self.last_poll.elapsed() < POLL_INTERVAL {
            return;
        }
        self.last_poll = Instant::now();
        if self.tail.is_none() {
            self.expire_damage_sessions(utc_now_millis());
            self.expire_old_attackers();
            return;
        }

        let read_result = self
            .tail
            .as_mut()
            .expect("tail was checked above")
            .read_new_complete_lines();

        match read_result {
            Ok(Some(new_text)) => {
                let report = parse_reader(Cursor::new(new_text.as_bytes()), None);
                match report {
                    Ok(mut report) => {
                        if let Some(listener) = report.listener.as_ref() {
                            if let Some(tail) = self.tail.as_mut() {
                                if tail.expected_character.as_deref().map_or(true, |expected| same_character(listener, expected)) {
                                    tail.listener = Some(listener.clone());
                                }
                            }
                        } else {
                            report.listener = self.tail.as_ref().and_then(|tail| tail.listener.clone());
                        }
                        self.apply_new_events(&report);
                        self.error = None;
                    }
                    Err(error) => {
                        self.error = Some(format!("Could not parse appended log data: {error}"));
                    }
                }
            }
            Ok(None) => {
                self.error = None;
            }
            Err(error) => {
                self.error = Some(format!("Could not read new log data: {error}"));
            }
        }

        self.expire_damage_sessions(utc_now_millis());
        self.expire_old_attackers();
    }

    fn apply_new_events(&mut self, report: &ParseReport) {
        self.apply_new_events_at(report, utc_now_millis());
    }

    fn apply_new_events_at(&mut self, report: &ParseReport, now_ms: i64) {
        // Both views consume the same parsed batch; the secondary window does
        // not run another parser or open its own Gamelog.
        self.outgoing.apply(report, now_ms);
        self.expire_old_attackers();
        let now = Instant::now();
        let mut updates = build_attacker_updates(report);
        // Keep new attackers deterministic when several first appear in one read batch.
        updates.sort_by(|a, b| a.pilot.to_lowercase().cmp(&b.pilot.to_lowercase()));

        // The card list groups and sorts by pilot. Damage events must instead
        // be processed in global chronological order to detect silent gaps
        // correctly, even when several encounters arrive in one read batch.
        let mut damage_hits = Vec::new();
        for update in updates {
            let previous = self.attackers.iter().find(|item| item.key == update.key);
            let previous_ship = previous.and_then(|item| item.ship.as_deref());
            // Complete a pilot-only identity when a later notification names
            // the hull. Never transfer damage from a different known hull.
            if previous.is_some() && previous_ship.is_none() && !update.ship_changed {
                if let Some(ship) = update.ship.as_deref() {
                    self.damage_session.resolve_unknown_ship(&update.key, ship);
                    if !update.is_npc {
                        self.player_damage_session.resolve_unknown_ship(&update.key, ship);
                    }
                }
            }
            for hit in &update.damage_hits {
                let ship = hit.ship.as_deref().or(previous_ship);
                damage_hits.push((hit.timestamp_ms, DamageSource::new(&update.key, ship), hit.amount, update.is_npc));
            }
            if let Some(index) = self.attackers.iter().position(|item| item.key == update.key) {
                let old_bucket = activity_bucket(self.attackers[index].last_seen.elapsed().as_secs());
                let should_promote = old_bucket > 0;

                self.attackers[index].last_seen = now;
                if update.ship_changed {
                    self.attackers[index].items.clear();
                }
                if let Some(ship) = update.ship {
                    if self.attackers[index].ship.as_ref().is_some_and(|old| old.to_lowercase() != ship.to_lowercase()) {
                        self.attackers[index].items.clear();
                    }
                    self.attackers[index].ship = Some(ship);
                }
                for item in update.items {
                    self.attackers[index].add_item(item);
                }
                self.attackers[index].record_neutralizers(update.neut_activations);

                // An attacker moves forward only when it re-enters the brightest activity tier.
                // Repeated hits while already in that tier do not change its relative position.
                if should_promote {
                    self.next_priority_order = self.next_priority_order.saturating_add(1);
                    self.attackers[index].priority_order = self.next_priority_order;
                }
            } else {
                self.next_priority_order = self.next_priority_order.saturating_add(1);
                let mut summary = update.into_summary(now);
                summary.priority_order = self.next_priority_order;
                self.attackers.push(summary);
            }
        }

        damage_hits.sort_by_key(|hit| hit.0);
        for (timestamp_ms, source, amount, is_npc) in damage_hits {
            if !is_npc {
                self.player_damage_session.record(now_ms, timestamp_ms, source.clone(), amount, self.damage_reset_seconds);
            }
            self.damage_session.record(now_ms, timestamp_ms, source, amount, self.damage_reset_seconds);
        }
        self.expire_damage_sessions(now_ms);
        sort_attackers_by_activity(&mut self.attackers);
    }

    fn expire_old_attackers(&mut self) {
        let expiry = Duration::from_secs((self.stale_window_minutes * 60.0).round() as u64);
        self.attackers
            .retain(|attacker| attacker.last_seen.elapsed() <= expiry);
        // Reorder only when an attacker crosses an activity tier. Within each tier,
        // priority_order preserves the established order instead of sorting by every hit.
        sort_attackers_by_activity(&mut self.attackers);
    }

    // Keep the PvP encounter independent of NPC damage, including its
    // inactivity timer. Toggling the filter restores the appropriate totals.
    fn expire_damage_sessions(&mut self, now_ms: i64) {
        self.damage_session.expire(now_ms, self.damage_reset_seconds);
        self.player_damage_session.expire(now_ms, self.damage_reset_seconds);
    }

    fn displayed_damage(&self) -> &DamageSession {
        if self.hide_npc { &self.player_damage_session } else { &self.damage_session }
    }

    fn visible_attackers(&self) -> Vec<&AttackerSummary> {
        let expiry = Duration::from_secs((self.stale_window_minutes * 60.0).round() as u64);
        let mut visible: Vec<_> = self.attackers
            .iter()
            .filter(|attacker| attacker.last_seen.elapsed() <= expiry && (!self.hide_npc || !attacker.is_npc))
            .collect();
        if self.sort_by_damage {
            // All shares have the same denominator. Sorting by exact HP is
            // equivalent to sorting by unrounded percentages. Stable sorting
            // preserves activity/priority order for equal damage amounts.
            visible.sort_by(|a, b| {
                let amount = |attacker: &AttackerSummary| self.displayed_damage().amount(
                    &DamageSource::new(&attacker.key, attacker.ship.as_deref()));
                amount(b).total_cmp(&amount(a))
            });
        }
        visible
    }
}

fn geometry_approximately_equal(a: WindowGeometry, b: WindowGeometry) -> bool {
    let position_matches = match (a.position, b.position) {
        (Some(a), Some(b)) => (a[0] - b[0]).abs() < 1.0 && (a[1] - b[1]).abs() < 1.0,
        // Missing compositor position should not itself trigger a save.
        _ => true,
    };
    position_matches
        && (a.size[0] - b.size[0]).abs() < 1.0
        && (a.size[1] - b.size[1]).abs() < 1.0
}

impl eframe::App for EveLogApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.poll_log();
        self.poll_discovery();
        // Clear idle rows even when no new log bytes arrived, regardless of
        // whether either native overlay is currently visible.
        self.outgoing.expire(utc_now_millis());
        #[cfg(target_os = "windows")]
        if let Some(hwnd) = crate::windows_window::root_handle(frame) {
            if self.windows_window.refresh(hwnd, self.windows_client_position,
                self.window_position.is_none(), self.windows_startup_area, false) {
                self.geometry_settle_until = Some(Instant::now() + Duration::from_millis(350));
            }
        }
        self.track_window_geometry(ctx);
        self.handle_edit_shortcut(ctx);
        self.poll_focus();
        self.flush_debounced_settings();
        let hidden = focus::should_hide(self.focus_only, self.overlay_mode.is_editing(),
            self.global_shortcut_available(), self.focus_tracker.status());
        self.native_visibility.apply(frame, hidden);
        #[cfg(target_os = "windows")]
        self.windows_window.set_hidden(hidden);
        let density = self.update_ui_density(ctx);

        if self.apply_startup_window_settings {
            ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(false));
            self.apply_window_level(ctx);
            self.apply_startup_window_settings = false;
        }

        if self.overlay_mode.is_editing() {
            let panel_alpha = self.panel_alpha();
            let panel_fill = Color32::from_rgba_unmultiplied(3, 3, 5, panel_alpha);

            let controls = egui::TopBottomPanel::top("controls")
                .frame(egui::Frame::default().fill(panel_fill).inner_margin(density.margin(2.0)))
                .show(ctx, |ui| {
                    // Lay out every control directly; no settings scrollbar.
                    // Measure the actual child layout even if the native
                    // viewport has not yet grown to fit it.
                    ui.vertical(|ui| {
                        if density.compact {
                            ui.spacing_mut().slider_width = density.points(64.0).max(36.0);
                        }
                        // At small widths use an explicit extra row, rather than
                        // letting the checkbox/slider pair overflow the wrapped row.
                        let transparency_fits_inline = ui.available_width() >= density.points(950.0);
                        ui.horizontal_wrapped(|ui| {
                            let open_label = if density.compact { "Open" } else { "Open log" };
                            if ui.button(open_label).on_hover_text("Select active Gamelog").clicked() {
                                self.choose_log();
                            }

                            let slider = egui::Slider::new(&mut self.stale_window_minutes, 1.0..=15.0);
                            let slider = if density.compact {
                                slider.text("Hide").suffix("m")
                            } else {
                                slider.text("Hide (min)")
                            };
                            let slider_response = ui.add_sized(
                                [density.points(if density.compact { 105.0 } else { 142.0 }), density.points(20.0).max(12.0)],
                                slider,
                            ).on_hover_text("Hide attackers after this many minutes");
                            if slider_response.changed() {
                                self.mark_settings_dirty();
                            }

                            let damage_label = if density.compact { "Reset dmg" } else { "Damage reset" };
                            let damage_slider = egui::Slider::new(
                                &mut self.damage_reset_seconds,
                                MIN_DAMAGE_RESET_SECS..=MAX_DAMAGE_RESET_SECS,
                            ).suffix("s").text(damage_label);
                            if ui.add_sized(
                                [density.points(if density.compact { 114.0 } else { 190.0 }), density.points(20.0).max(12.0)],
                                damage_slider,
                            ).on_hover_text("Reset damage percentages after this many seconds without incoming damage (excluding NPCs when hidden)").changed() {
                                self.expire_damage_sessions(utc_now_millis());
                                self.mark_settings_dirty();
                            }

                            let sort_label = if density.compact { "Sort %" } else { "Sort by damage" };
                            if ui.checkbox(&mut self.sort_by_damage, sort_label)
                                .on_hover_text("Highest incoming damage share first").changed() {
                                self.overlay_mode.activity(Instant::now());
                                self.save_settings_now();
                            }

                            if ui.checkbox(&mut self.hide_npc, "Hide NPC")
                                .on_hover_text("Hide recognized NPC attackers and exclude their damage from percentages").changed() {
                                self.overlay_mode.activity(Instant::now());
                                self.save_settings_now();
                            }

                            let top_label = if density.compact { "On top" } else { "Always on top" };
                            if ui.checkbox(&mut self.always_on_top, top_label)
                                .on_hover_text("Keep the settings window on top; the overlay is always on top").changed() {
                                self.overlay_mode.activity(Instant::now());
                                self.apply_window_level(ctx);
                                self.save_settings_now();
                            }

                            if transparency_fits_inline {
                                self.draw_transparency_controls(ui, ctx, density);
                            }
                        });
                        if !transparency_fits_inline {
                            self.draw_transparency_controls(ui, ctx, density);
                        }
                        self.draw_focus_and_hotkey_controls(ui, density);
                    }).response.rect.height()
                });
            let required_height = controls.inner + 2.0 * density.points(2.0).round()
                + density.points(28.0).max(24.0);
            let rect = ctx.screen_rect();
            let adjustment = self.settings_height.adjust(rect.height(), required_height);
            // AppKit may resize from its bottom edge when the temporary
            // settings panel grows. Keep the same top-left content anchor.
            #[cfg(target_os = "macos")]
            if adjustment.expand_to.is_some() {
                self.macos_anchor.begin_from_viewport(ctx);
            }
            if let Some(minimum) = adjustment.minimum {
                ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(
                    egui::vec2(MIN_WINDOW_SIZE[0], minimum)
                ));
            }
            if let Some(height) = adjustment.expand_to {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(
                    egui::vec2(rect.width(), height)
                ));
                #[cfg(target_os = "macos")]
                self.macos_anchor.place_for_mode(ctx, true);
                // A programmatic expansion must not restart the idle timer
                // or overwrite the user's saved overlay geometry.
                self.geometry_settle_until = Some(Instant::now() + Duration::from_millis(300));
                ctx.request_repaint();
            }
        }

        self.show_outgoing_window(ctx, hidden);

        // Keep the window mapped, but render an explicitly transparent,
        // empty viewport. Do not write the temporary 100% into the profile.
        // On macOS the native opacity override also removes stale outlines.
        if hidden {
            egui::CentralPanel::default()
                .frame(egui::Frame::default()
                    .fill(Color32::from_rgba_unmultiplied(0, 0, 0, self.effective_panel_alpha(true))))
                .show(ctx, |_| {});
            ctx.request_repaint_after(Duration::from_millis(150));
            return;
        }

        let panel_alpha = self.effective_panel_alpha(false);
        egui::CentralPanel::default()
            .frame(egui::Frame::default()
                .fill(Color32::from_rgba_unmultiplied(3, 3, 5, panel_alpha))
                .inner_margin(density.margin(2.0)))
            .show(ctx, |ui| {
                // Status hints are only useful while configuring a log.
                // The live overlay stays silent when there is no combat to show.
                if self.overlay_mode.is_editing() {
                    if let Some(error) = &self.error {
                        ui.add(egui::Label::new(
                            RichText::new(error).color(Color32::from_rgb(255, 120, 120))
                        ).wrap());
                        return;
                    }
                }

                let attackers = self.visible_attackers();
                if attackers.is_empty() {
                    return;
                }

                let damage = self.displayed_damage();
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for attacker in attackers {
                            draw_attacker(ui, attacker, panel_alpha, density, damage, self.damage_reset_seconds);
                            ui.add_space(density.points(3.0));
                        }
                    });
            });

        // Keep the window editable throughout an active pointer interaction,
        // and evaluate expiry only AFTER processing all settings changes.
        // Merely receiving combat log lines or hovering never resets the timer.
        let now = Instant::now();
        if self.overlay_mode.is_editing() && ctx.input(|input| input.pointer.any_down()) {
            self.overlay_mode.activity(now);
        }
        if self.overlay_mode.expire(now) {
            self.hotkey_editor = None;
            self.recording_hotkey = false;
            self.apply_window_mode(ctx);
        } else if let Some(seconds) = self.overlay_mode.seconds_left(now) {
            draw_edit_countdown(ctx, seconds, density);
        }

        ctx.request_repaint_after(Duration::from_millis(150));
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        Color32::TRANSPARENT.to_normalized_gamma_f32()
    }

    fn auto_save_interval(&self) -> Duration {
        Duration::MAX
    }
}

impl Drop for EveLogApp {
    fn drop(&mut self) {
        let has_pending_changes =
            self.pending_geometry.is_some() || self.settings_dirty_since.is_some();

        if has_pending_changes {
            if let Some(geometry) = self.pending_geometry.take() {
                self.remember_geometry(geometry);
            }
            self.save_settings_now();
        }
    }
}

/// A foreground paint-only number centered in the application window. It does
/// not cover controls with an interactive widget or steal mouse/keyboard input.
fn draw_edit_countdown(ctx: &egui::Context, seconds: u64, density: UiDensity) {
    let center = ctx.screen_rect().center();
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("edit_countdown")));
    let font = egui::FontId::proportional(density.points(42.0).max(22.0));
    let text = seconds.to_string();
    for (x, y) in [(-1.5, 0.0), (1.5, 0.0), (0.0, -1.5), (0.0, 1.5)] {
        painter.text(center + egui::vec2(x, y), egui::Align2::CENTER_CENTER, &text, font.clone(), Color32::BLACK);
    }
    painter.text(center, egui::Align2::CENTER_CENTER, text, font, Color32::WHITE);
}

fn activity_bucket(age_secs: u64) -> u8 {
    if age_secs <= RECENT_BRIGHT_SECS {
        0
    } else if age_secs <= RECENT_ACTIVE_SECS {
        1
    } else {
        2
    }
}

fn sort_attackers_by_activity(attackers: &mut [AttackerSummary]) {
    let now = Instant::now();
    attackers.sort_by(|a, b| {
        activity_bucket(now.duration_since(a.last_seen).as_secs())
            .cmp(&activity_bucket(now.duration_since(b.last_seen).as_secs()))
            .then_with(|| b.priority_order.cmp(&a.priority_order))
    });
}

fn attacker_header(
    attacker: &AttackerSummary,
    age: u64,
    title_color: Color32,
    density: UiDensity,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        &attacker.display_name(),
        0.0,
        egui::TextFormat {
            font_id: egui::FontId::proportional(density.heading_size()),
            color: title_color,
            ..Default::default()
        },
    );
    // Keep the timer directly after the pilot, in the same wrapping label.
    job.append(
        &format!(" · {}", format_age(age)),
        0.0,
        egui::TextFormat {
            font_id: egui::FontId::proportional(density.points(12.0).max(8.5)),
            color: Color32::from_gray(150),
            ..Default::default()
        },
    );
    job
}

fn draw_attacker(
    ui: &mut egui::Ui,
    attacker: &AttackerSummary,
    panel_alpha: u8,
    density: UiDensity,
    damage: &DamageSession,
    damage_reset_seconds: u64,
) {
    let age = attacker.last_seen.elapsed().as_secs();
    // The central panel already paints the selected background alpha. Do not
    // paint another translucent layer over each card: that would make cards
    // more opaque than the transparency percentage selected by the user.
    let card_fill = if panel_alpha == 255 {
        Color32::from_rgb(6, 6, 9)
    } else {
        Color32::TRANSPARENT
    };
    let (stroke_color, title_color) = activity_style(age);

    egui::Frame::group(ui.style())
        .fill(card_fill)
        .stroke(egui::Stroke::new(1.0_f32, stroke_color))
        .inner_margin(density.margin(4.0))
        .show(ui, |ui| {
            let width = ui.available_width();
            if width.is_finite() && width > 0.0 {
                ui.set_min_width(width);
            }
            ui.spacing_mut().item_spacing.y = density.points(2.0);
            let source = DamageSource::new(&attacker.key, attacker.ship.as_deref());
            let percentage = damage.share_percent(&source);
            let percent_font = egui::FontId::proportional(density.heading_size());
            // Anchor the glyphs to the card's available right edge, not to
            // the variable-width header label or the label's own allocation.
            let percent_width = ui.painter().layout_no_wrap("100%".to_owned(), percent_font.clone(), title_color).size().x + 2.0;
            let row_rect = ui.available_rect_before_wrap();
            let header_width = (row_rect.width() - percent_width - ui.spacing().item_spacing.x).max(1.0);
            let percentage_text = format!("{percentage:.0}%");
            let percentage_color = if percentage > 0.0 { title_color } else { Color32::from_gray(150) };
            let percentage_height = ui.painter().layout_no_wrap(percentage_text.clone(), percent_font.clone(), percentage_color).size().y;
            ui.allocate_ui_with_layout(
                egui::vec2(header_width, percentage_height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_max_width(header_width);
                    ui.add(egui::Label::new(attacker_header(attacker, age, title_color, density)).wrap())
                        .on_hover_text("Time since the last hostile event from this pilot");
                },
            );
            let percentage_rect = ui.painter().text(
                egui::pos2(row_rect.right(), row_rect.top()),
                egui::Align2::RIGHT_TOP,
                percentage_text,
                percent_font,
                percentage_color,
            );
            ui.interact(percentage_rect, ui.id().with(("damage_share", &attacker.key)), egui::Sense::hover())
                .on_hover_text(format!(
                    "Current encounter: {:.1} HP / {:.1} HP ({percentage:.2}%). Resets after {damage_reset_seconds}s without incoming damage.",
                    damage.amount(&source), damage.total(),
                ));

            if attacker.items.is_empty() {
                ui.add(egui::Label::new(
                    RichText::new("Weapon or module not logged").small().color(Color32::from_gray(150))
                ).wrap());
            }
            for item in &attacker.items {
                let icon = match item.kind {
                    ThreatItemKind::Weapon => "⊕",
                    ThreatItemKind::Module => "◈",
                };
                let response = ui.add(egui::Label::new(
                    RichText::new(format!("{icon} {}", item.display_name()))
                        .strong()
                        .color(Color32::from_rgb(236, 236, 236))
                ).wrap());
                // Classification and uncertainty are available on deliberate
                // hover only. Keep the live card free of explanatory rows.
                let mut tooltip = item.class_name.clone();
                if let Some(tracker) = &item.neutralizer {
                    tooltip.push_str(&format!("\nEstimated peak number of identical neutralizers in this encounter; {}s observation window. Not an exact fitting or active-module count.", tracker.window_seconds()));
                }
                if let Some(note) = &item.note {
                    if !tooltip.is_empty() {
                        tooltip.push('\n');
                    }
                    tooltip.push_str(note);
                }
                if !tooltip.is_empty() {
                    response.on_hover_text(tooltip);
                }
            }
        });
}

fn activity_style(age_secs: u64) -> (Color32, Color32) {
    match activity_bucket(age_secs) {
        0 => (Color32::from_rgb(105, 32, 32), Color32::from_rgb(255, 255, 255)),
        1 => (Color32::from_rgb(76, 28, 28), Color32::from_rgb(240, 240, 240)),
        _ => (Color32::from_rgb(42, 42, 48), Color32::from_rgb(218, 218, 218)),
    }
}

fn format_age(age_secs: u64) -> String {
    if age_secs < 60 {
        format!("{age_secs}s")
    } else {
        format!("{}m {:02}s", age_secs / 60, age_secs % 60)
    }
}

fn build_attacker_updates(report: &ParseReport) -> Vec<AttackerAccumulator> {
    let mut ship_by_pilot: HashMap<String, String> = HashMap::new();

    for event in &report.events {
        match event {
            ParsedEvent::Damage {
                direction: Direction::Incoming,
                counterparty,
                ..
            } => add_ship_observation(&mut ship_by_pilot, counterparty),
            ParsedEvent::EnergyEffect {
                perspective: Perspective::Incoming,
                counterparty,
                ..
            } => add_ship_observation(&mut ship_by_pilot, counterparty),
            ParsedEvent::WarpAttempt { source, target, .. } => {
                add_ship_observation(&mut ship_by_pilot, source);
                add_ship_observation(&mut ship_by_pilot, target);
            }
            _ => {}
        }
    }

    let mut grouped: HashMap<String, AttackerAccumulator> = HashMap::new();

    for event in &report.events {
        match event {
            ParsedEvent::Damage {
                direction: Direction::Incoming,
                timestamp,
                counterparty,
                weapon,
                amount,
                ..
            } => {
                let mut identity = parse_actor_identity(counterparty);
                if identity.ship.is_none() {
                    identity.ship = grouped.get(&identity.key).and_then(|entry| entry.ship.clone())
                        .or_else(|| ship_by_pilot.get(&identity.key).cloned());
                }

                let entry = grouped
                    .entry(identity.key.clone())
                    .or_insert_with(|| AttackerAccumulator::from_identity(&identity));

                entry.observe_ship(identity.ship);

                if let Some((timestamp_ms, amount)) = timestamp_millis(timestamp).zip(*amount) {
                    if amount.is_finite() && amount > 0.0 {
                        entry.damage_hits.push(DamageHit {
                            ship: entry.ship.clone(),
                            timestamp_ms,
                            amount,
                        });
                    }
                }

                if let Some(weapon_name) = weapon.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                    let (class_name, note) = classify_weapon(weapon_name);
                    entry.add_item(ThreatItem {
                        name: weapon_name.to_owned(),
                        class_name,
                        note,
                        kind: ThreatItemKind::Weapon,
                        neutralizer: None,
                    });
                }
            }
            ParsedEvent::EnergyEffect {
                timestamp,
                action,
                perspective: Perspective::Incoming,
                counterparty,
                module,
                ..
            } => {
                let mut identity = parse_actor_identity(counterparty);
                if identity.ship.is_none() {
                    identity.ship = grouped.get(&identity.key).and_then(|entry| entry.ship.clone())
                        .or_else(|| ship_by_pilot.get(&identity.key).cloned());
                }

                let entry = grouped
                    .entry(identity.key.clone())
                    .or_insert_with(|| AttackerAccumulator::from_identity(&identity));

                entry.observe_ship(identity.ship);

                let window = if *action == EnergyAction::EnergyNeutralized {
                    observation_window_ms(module)
                } else {
                    None
                };
                if window.is_some() {
                    if let Some(timestamp_ms) = timestamp_millis(timestamp) {
                        entry.neut_activations.push(NeutralizerActivation {
                            module_key: module_key(module),
                            timestamp_ms,
                        });
                    }
                }
                entry.add_item(ThreatItem {
                    name: module.clone(),
                    class_name: classify_module(module),
                    note: None,
                    kind: ThreatItemKind::Module,
                    neutralizer: window.map(NeutralizerCounter::new),
                });
            }
            ParsedEvent::WarpAttempt { action, source, target, .. } => {
                let target_identity = parse_actor_identity(target);
                let is_local = locale::is_self_actor(target) || locale::is_self_actor(&target_identity.pilot)
                    || report.listener.as_ref().is_some_and(|listener| listener.to_lowercase() == target_identity.key);
                let mut identity = parse_actor_identity(source);
                if is_local && !locale::is_self_actor(&identity.pilot)
                    && !report.listener.as_ref().is_some_and(|listener| listener.to_lowercase() == identity.key) {
                    if identity.ship.is_none() { identity.ship = grouped.get(&identity.key).and_then(|entry| entry.ship.clone())
                        .or_else(|| ship_by_pilot.get(&identity.key).cloned()); }
                    let entry = grouped.entry(identity.key.clone())
                        .or_insert_with(|| AttackerAccumulator::from_identity(&identity));
                    entry.observe_ship(identity.ship);
                    let class_name = match action {
                        WarpAction::ScrambleAttempt => "Warp scrambler",
                        WarpAction::DisruptionAttempt => "Warp disruptor",
                    };
                    entry.add_item(ThreatItem {
                        name: format!("{class_name} attempt"),
                        class_name: class_name.into(),
                        note: Some("Exact module model is not logged.".into()),
                        kind: ThreatItemKind::Module,
                        neutralizer: None,
                    });
                }
            }
            _ => {}
        }
    }

    grouped.into_values().collect()
}

fn add_ship_observation(map: &mut HashMap<String, String>, actor: &str) {
    let identity = parse_actor_identity(actor);
    if let Some(ship) = identity.ship {
        if !identity.key.is_empty() && !locale::is_self_actor(&identity.key) {
            map.insert(identity.key, ship);
        }
    }
}

fn parse_actor_identity(actor: &str) -> ActorIdentity {
    let value = actor.trim().trim_matches('/').trim();

    // Exact entity names may themselves contain parentheses. Match the
    // complete type name before interpreting the player's formatted identity.
    if is_npc_name(value) {
        return ActorIdentity {
            key: format!("npc:{}", value.to_lowercase()),
            pilot: value.to_owned(),
            ship: None,
            is_npc: true,
        };
    }

    if let Some(bracket_start) = value.find('[') {
        if let Some(bracket_end_rel) = value[bracket_start + 1..].find(']') {
            let bracket_end = bracket_start + 1 + bracket_end_rel;
            let after_bracket = value[bracket_end + 1..].trim();
            if let Some(ship_text) = after_bracket
                .strip_prefix('(')
                .and_then(|text| text.strip_suffix(')'))
            {
                let pilot = value[..bracket_start].trim();
                let ship = ship_text.trim();
                if !pilot.is_empty() && !ship.is_empty() {
                    return ActorIdentity {
                        key: pilot.to_lowercase(),
                        pilot: pilot.to_owned(),
                        ship: Some(ship.to_owned()),
                        is_npc: false,
                    };
                }
            }
        }
    }

    // When the corporation is hidden, the common Pilot (Ship) layout remains.
    if let Some((pilot, ship)) = value.strip_suffix(')').and_then(|v| v.rsplit_once('(')) {
        let pilot = pilot.trim();
        let ship = ship.trim();
        if !pilot.is_empty() && !ship.is_empty() && !pilot.contains('/') {
            return ActorIdentity {
                key: pilot.to_lowercase(), pilot: pilot.to_owned(), ship: Some(ship.to_owned()), is_npc: false,
            };
        }
    }

    let parts: Vec<&str> = value
        .split('/')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if parts.len() >= 2 {
        let first = parts[0].trim();
        let second = parts[1].trim();
        let (ship, pilot) = if !is_ship_name(first) && is_ship_name(second) {
            (second, if parts.len() >= 3 { first } else { strip_trailing_corp_ticker(first) })
        } else {
            (first, if parts.len() >= 3 { second } else { strip_trailing_corp_ticker(second) })
        };
        if !ship.is_empty() && !pilot.is_empty() {
            return ActorIdentity {
                key: pilot.to_lowercase(),
                pilot: pilot.to_owned(),
                ship: Some(ship.to_owned()),
                is_npc: false,
            };
        }
    }

    // Bare names are classified by exact static type name, not merely by
    // absence of hull/corporation metadata or a faction-name prefix.
    ActorIdentity {
        key: value.to_lowercase(),
        pilot: value.to_owned(),
        ship: None,
        is_npc: false,
    }
}

fn strip_trailing_corp_ticker(value: &str) -> &str {
    let Some((pilot, ticker)) = value.rsplit_once(' ') else {
        return value;
    };
    let ticker = ticker.trim();
    let looks_like_ticker = (2..=6).contains(&ticker.len())
        && ticker
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '.')
        && ticker.chars().any(|ch| ch.is_ascii_uppercase());

    if looks_like_ticker && !pilot.trim().is_empty() {
        pilot.trim()
    } else {
        value
    }
}

fn classify_weapon(name: &str) -> (String, Option<String>) {
    let canonical = canonical_type_name(name).unwrap_or(name);
    let lower = canonical.to_lowercase();

    if lower.contains("rapid heavy missile launcher") {
        return ("Rapid Heavy launcher".into(), None);
    }
    if lower.contains("rapid light missile launcher") {
        return ("Rapid Light launcher".into(), None);
    }
    if lower.contains("cruise missile launcher") {
        return ("Cruise launcher".into(), None);
    }
    if lower.contains("heavy missile launcher") {
        return ("Heavy launcher".into(), None);
    }
    if lower.contains("autocannon") || lower.contains("repeating cannon") {
        return ("Autocannon".into(), None);
    }
    if lower.contains("artillery") || lower.contains("howitzer") {
        return ("Artillery".into(), None);
    }
    if lower.contains("pulse laser") {
        return ("Pulse laser".into(), None);
    }
    if lower.contains("beam laser") {
        return ("Beam laser".into(), None);
    }
    if lower.contains("blaster") {
        return ("Blaster".into(), None);
    }
    if lower.contains("railgun") {
        return ("Railgun".into(), None);
    }
    if lower.contains("torpedo launcher") {
        return ("Torpedo launcher".into(), None);
    }
    if lower.contains("rocket launcher") {
        return ("Rocket launcher".into(), None);
    }
    if lower.contains("disintegrator") || lower.contains("entropic") {
        return ("Entropic disintegrator".into(), None);
    }
    if lower.contains("cruise missile") {
        return (
            "Cruise missile ammunition".into(),
            Some("The log shows missile type, not always launcher model.".into()),
        );
    }
    if lower.contains("heavy missile") {
        return (
            "Heavy missile ammunition".into(),
            Some("This line cannot distinguish Rapid Heavy from a standard Heavy launcher.".into()),
        );
    }
    if lower.contains("light missile") {
        return (
            "Light missile ammunition".into(),
            Some("The launcher model is not shown in this combat line.".into()),
        );
    }
    if lower.contains("torpedo") {
        return (
            "Torpedo ammunition".into(),
            Some("The launcher model is not shown in this combat line.".into()),
        );
    }
    if lower.contains("rocket") {
        return (
            "Rocket ammunition".into(),
            Some("The launcher model is not shown in this combat line.".into()),
        );
    }
    if contains_any(&lower, &["praetor", "berserker", "ogre", "wasp"]) {
        return ("Heavy combat drone".into(), None);
    }
    if contains_any(&lower, &["infiltrator", "vespa", "hammerhead", "valkyrie"]) {
        return ("Medium combat drone".into(), None);
    }
    if contains_any(&lower, &["acolyte", "hobgoblin", "warrior", "hornet"]) {
        return ("Light combat drone".into(), None);
    }
    if contains_any(&lower, &["garde", "bouncer", "curator", "warden"]) {
        return ("Sentry drone".into(), None);
    }
    if contains_any(
        &lower,
        &[
            "emp ",
            "fusion ",
            "phased plasma",
            "titanium sabot",
            "depleted uranium",
            "barrage",
            "hail ",
            "republic fleet",
            "faction fusion",
        ],
    ) {
        return (
            "Projectile ammunition".into(),
            Some("Ammo alone cannot distinguish autocannon from artillery.".into()),
        );
    }

    if let Some((class, note)) = locale::localized_weapon_family(name) {
        return (class.into(), note.map(str::to_owned));
    }
    ("Unclassified weapon".into(), None)
}

fn classify_module(name: &str) -> String {
    let lower = canonical_type_name(name).unwrap_or(name).to_lowercase();
    if lower.contains("neutralizer") {
        "Energy neutralizer".into()
    } else if lower.contains("nosferatu") {
        "Energy nosferatu".into()
    } else if lower.contains("scrambler") {
        "Warp scrambler".into()
    } else if lower.contains("disruptor") {
        "Warp disruptor".into()
    } else {
        locale::localized_module_family(name).unwrap_or("Hostile module").into()
    }
}

fn kind_rank(kind: ThreatItemKind) -> usize {
    match kind {
        ThreatItemKind::Weapon => 0,
        ThreatItemKind::Module => 1,
    }
}


fn contains_any(value: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| value.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn neut_line(timestamp: &str, ship: &str, pilot: &str, module: &str, color: &str) -> String {
        format!("[ {timestamp} ] (combat) <color={color}><b>419 GJ</b> energy neutralized {ship} / {pilot} TSTA / - {module}\n")
    }

    fn observed_neut_count(app: &EveLogApp, pilot: &str, module: &str) -> Option<usize> {
        app.attackers.iter().find(|attacker| attacker.pilot == pilot)?
            .items.iter().find(|item| item.name == module)?.neutralizer.as_ref()?.estimated_count()
    }

    #[test]
    fn counts_neutralizers_across_batches_using_log_time() {
        let mut app = EveLogApp::new(AppSettings::default());
        let module = "Heavy Abyssal Energy Neutralizer";
        for (timestamp, expected) in [("2026.12.16 23:59:55", 1), ("2026.12.17 00:00:15", 2),
            ("2026.12.17 00:00:19", 2), ("2026.12.17 00:00:39", 2)] {
            let line = neut_line(timestamp, "Nightmare", "Alpha", module, "0xffe57f7f");
            let report = eve_log_parser::parse_text(&line, None);
            app.apply_new_events(&report);
            assert_eq!(observed_neut_count(&app, "Alpha", module), Some(expected));
        }
        assert_eq!(app.attackers[0].items[0].display_name(), "≈2× Heavy Abyssal Energy Neutralizer");
    }

    #[test]
    fn neutralizer_counts_are_separate_for_pilot_and_exact_model() {
        let mut app = EveLogApp::new(AppSettings::default());
        let t = "2026.12.17 00:01:00";
        let heavy = "Heavy Abyssal Energy Neutralizer";
        let medium = "Medium Energy Neutralizer II";
        let line = neut_line(t, "Nightmare", "Alpha", heavy, "0xffe57f7f");
        let log = format!("{line}{line}{}{}{}", neut_line(t, "Nightmare", "Beta", heavy, "0xffe57f7f"),
            neut_line(t, "Nightmare", "Alpha", medium, "0xffe57f7f"),
            neut_line(t, "Nightmare", "Alpha", heavy, "0xff7fffff"));
        app.apply_new_events(&eve_log_parser::parse_text(&log, None));
        assert_eq!(observed_neut_count(&app, "Alpha", heavy), Some(2));
        assert_eq!(observed_neut_count(&app, "Alpha", medium), Some(1));
        assert_eq!(observed_neut_count(&app, "Beta", heavy), Some(1));
    }

    #[test]
    fn new_ship_and_expired_contact_reset_the_neutralizer_estimate() {
        let mut app = EveLogApp::new(AppSettings::default());
        let module = "Heavy Abyssal Energy Neutralizer";
        let line = neut_line("2026.12.17 00:01:00", "Nightmare", "Alpha", module, "0xffe57f7f");
        app.apply_new_events(&eve_log_parser::parse_text(&format!("{line}{line}"), None));
        assert_eq!(observed_neut_count(&app, "Alpha", module), Some(2));
        // Both hulls appear in the same polling batch. Keep only the current hull.
        let switched = format!("{}{}", neut_line("2026.12.17 00:01:05", "Nightmare", "Alpha", module, "0xffe57f7f"),
            neut_line("2026.12.17 00:01:06", "Vargur", "Alpha", module, "0xffe57f7f"));
        app.apply_new_events(&eve_log_parser::parse_text(&switched, None));
        assert_eq!(app.attackers[0].ship.as_deref(), Some("Vargur"));
        assert_eq!(observed_neut_count(&app, "Alpha", module), Some(1));
        app.attackers[0].last_seen = Instant::now() - Duration::from_secs(301);
        let new_contact = neut_line("2026.12.17 00:07:00", "Vargur", "Alpha", module, "0xffe57f7f");
        app.apply_new_events(&eve_log_parser::parse_text(&new_contact, None));
        assert_eq!(observed_neut_count(&app, "Alpha", module), Some(1));
    }

    #[test]
    fn hide_npc_filters_cards_and_excludes_their_damage_from_sorting_and_shares() {
        let mut app = EveLogApp::new(AppSettings { sort_by_damage: true, ..Default::default() });
        let now = timestamp_millis("2026.12.17 00:01:00").unwrap();
        let log = concat!(
            "[2026.12.17 00:01:00] (combat) 300 from Angel Tribunus - Nova Light Missile - Hits\n",
            "[2026.12.17 00:01:00] (combat) 60 from PlayerExample[TST](Nightmare) - Mega Pulse Laser II - Hits\n",
            "[2026.12.17 00:01:00] (combat) 30 from Unknown Capsuleer Example - Nova Light Missile - Hits\n",
            "[2026.12.17 00:01:00] (combat) 10 from Angel Seizer[TST](Vargur) - 800mm Repeating Cannon II - Hits\n",
            "[2026.12.17 00:01:00] (combat) 100 from Angel Seizer - Nova Heavy Missile - Hits\n",
        );
        app.apply_new_events_at(&eve_log_parser::parse_text(log, None), now);
        assert_eq!(app.visible_attackers().len(), 5);
        assert!(app.visible_attackers()[0].is_npc);
        assert_eq!(app.displayed_damage().total(), 500.0);
        app.hide_npc = true;
        let visible = app.visible_attackers();
        assert_eq!(visible.iter().map(|a| a.pilot.as_str()).collect::<Vec<_>>(),
            vec!["PlayerExample", "Unknown Capsuleer Example", "Angel Seizer"]);
        assert!(visible.iter().all(|actor| !actor.is_npc));
        assert_eq!(app.displayed_damage().total(), 100.0);
        assert_eq!(app.displayed_damage().share_percent(&DamageSource::new("PlayerExample", Some("Nightmare"))), 60.0);
        assert_eq!(app.displayed_damage().share_percent(&DamageSource::new("Angel Seizer", Some("Vargur"))), 10.0);
        let settings = serde_json::to_string(&app.current_settings()).unwrap();
        let restored: AppSettings = serde_json::from_str(&settings).unwrap();
        assert!(restored.hide_npc);
        assert!(!serde_json::from_str::<AppSettings>("{}").unwrap().hide_npc);
        app.hide_npc = false;
        assert_eq!(app.visible_attackers().len(), 5);
        assert_eq!(app.displayed_damage().total(), 500.0);
    }

    #[test]
    fn npc_fire_does_not_extend_player_damage_session() {
        let mut app = EveLogApp::new(AppSettings { hide_npc: true, damage_reset_seconds: 10, ..Default::default() });
        let start = timestamp_millis("2026.12.17 00:01:00").unwrap();
        let log = concat!(
            "[2026.12.17 00:01:00] (combat) 100 from PlayerExample[TST](Nightmare) - Mega Pulse Laser II - Hits\n",
            "[2026.12.17 00:01:06] (combat) 200 from Angel Primus - Nova Heavy Missile - Hits\n",
        );
        app.apply_new_events_at(&eve_log_parser::parse_text(log, None), start + 6_000);
        assert_eq!(app.displayed_damage().total(), 100.0);
        app.expire_damage_sessions(start + 10_000);
        assert_eq!(app.displayed_damage().total(), 0.0);
        app.hide_npc = false;
        assert_eq!(app.displayed_damage().total(), 300.0);
        app.clear_monitoring();
        assert_eq!(app.damage_session.total(), 0.0);
        assert_eq!(app.player_damage_session.total(), 0.0);
    }

    #[test]
    fn npc_module_only_card_is_hidden() {
        let mut app = EveLogApp::new(AppSettings { hide_npc: true, ..Default::default() });
        let log = concat!(
            "Listener: ExamplePilot\n",
            "[2026.12.17 00:01:00] (combat) <b>Warp scramble attempt</b> <font>from</font> <b>Arch Gistii Thug</b> <font>to</font> <b>Nightmare / ExamplePilot TST /</b>\n",
        );
        let report = eve_log_parser::parse_text(log, None);
        app.apply_new_events(&report);
        assert!(app.visible_attackers().is_empty());
        app.hide_npc = false;
        assert_eq!(app.visible_attackers().len(), 1);
        assert!(app.visible_attackers()[0].is_npc);
    }

    #[test]
    fn damage_share_uses_incoming_hp_from_localized_and_plain_log_lines() {
        let mut app = EveLogApp::new(AppSettings::default());
        let now = timestamp_millis("2026.12.17 00:01:00").unwrap();
        let log = concat!(
            "[2026.12.17 00:00:20] (combat) 200 from Alpha[TSTA](Nightmare) - Mega Pulse Laser II - Hits\n",
            "[2026.12.17 00:00:55] (бой) 100 от Alpha[TSTA](Nightmare) - Mega Pulse Laser II - Попадание\n",
            "[2026.12.17 00:00:56] (combat) <color=0xffcc0000><b>700</b> <font>from</font> <b>Beta[TSTB](Vargur)</b> - 800mm Repeating Cannon II - Hits\n",
            "[2026.12.17 00:00:57] (combat) 900 to Alpha[TSTA](Nightmare) - Mega Pulse Laser II - Hits\n",
            "[2026.12.17 00:00:58] (combat) Alpha misses you completely - Mega Pulse Laser II\n",
            "[2026.12.17 00:00:59] (combat) Gamma - Mega Pulse Laser II - Hits\n",
            "[2026.12.17 00:01:00] (combat) <color=0xffe57f7f><b>419 GJ</b> energy neutralized Nightmare / Delta TSTA / - Heavy Abyssal Energy Neutralizer\n",
        );
        let report = eve_log_parser::parse_text(log, None);
        app.apply_new_events_at(&report, now);
        let a = DamageSource::new("Alpha", Some("Nightmare"));
        let b = DamageSource::new("Beta", Some("Vargur"));
        let totals = &app.damage_session;
        assert_eq!(totals.total(), 1000.0);
        assert_eq!(totals.share_percent(&a), 30.0);
        assert_eq!(totals.share_percent(&b), 70.0);
        assert_eq!(totals.share_percent(&DamageSource::new("Delta", Some("Nightmare"))), 0.0);
        // A shorter hide timer has no effect on the damage denominator.
        app.stale_window_minutes = 1.0;
        app.attackers.iter_mut().find(|actor| actor.pilot == "Beta").unwrap().last_seen =
            Instant::now() - Duration::from_secs(61);
        app.expire_old_attackers();
        assert!(!app.attackers.iter().any(|actor| actor.pilot == "Beta"));
        app.damage_session.expire(now + 55_999, app.damage_reset_seconds);
        assert_eq!(app.damage_session.share_percent(&a), 30.0);
        assert_eq!(app.damage_session.share_percent(&b), 70.0);
        app.damage_session.expire(now + 56_000, app.damage_reset_seconds);
        assert_eq!(app.damage_session.total(), 0.0);
    }

    #[test]
    fn damage_reset_is_global_and_batch_processing_is_chronological() {
        let mut app = EveLogApp::new(AppSettings {
            damage_reset_seconds: 10,
            ..AppSettings::default()
        });
        let start = timestamp_millis("2026.12.17 00:00:00").unwrap();
        let log = concat!(
            "[2026.12.17 00:00:00] (combat) 900 from Beta[TST](Vargur) - 800mm Repeating Cannon II - Hits\n",
            "[2026.12.17 00:00:15] (combat) 100 from Alpha[TST](Nightmare) - Mega Pulse Laser II - Hits\n",
            "[2026.12.17 00:00:20] (combat) 300 from Beta[TST](Vargur) - 800mm Repeating Cannon II - Hits\n",
        );
        let a = DamageSource::new("Alpha", Some("Nightmare"));
        let b = DamageSource::new("Beta", Some("Vargur"));
        app.apply_new_events_at(&eve_log_parser::parse_text(log, None), start + 20_000);
        assert_eq!(app.damage_session.total(), 400.0);
        assert_eq!(app.damage_session.share_percent(&a), 25.0);
        assert_eq!(app.damage_session.share_percent(&b), 75.0);
        // Old hits remain in the totals until all attackers stop dealing
        // damage. Other combat activity must not extend the damage deadline.
        let noise = concat!(
            "[2026.12.17 00:00:28] (combat) 900 to Alpha[TST](Nightmare) - Mega Pulse Laser II - Hits\n",
            "[2026.12.17 00:00:29] (combat) Beta misses you completely - 800mm Repeating Cannon II\n",
            "[2026.12.17 00:00:29] (combat) <color=0xffe57f7f><b>419 GJ</b> energy neutralized Nightmare / Alpha TST / - Heavy Abyssal Energy Neutralizer\n",
        );
        app.apply_new_events_at(&eve_log_parser::parse_text(noise, None), start + 29_999);
        assert_eq!(app.damage_session.share_percent(&a), 25.0);
        assert_eq!(app.damage_session.share_percent(&b), 75.0);
        app.damage_session.expire(start + 30_000, app.damage_reset_seconds);
        assert_eq!(app.damage_session.share_percent(&a), 0.0);
        assert_eq!(app.damage_session.share_percent(&b), 0.0);
        assert_eq!(app.attackers.len(), 2);

        let next = "[2026.12.17 00:00:31] (combat) 20 from Alpha[TST](Nightmare) - Hits";
        app.apply_new_events_at(&eve_log_parser::parse_text(next, None), start + 31_000);
        assert_eq!(app.damage_session.total(), 20.0);
        assert_eq!(app.damage_session.share_percent(&a), 100.0);
        assert_eq!(app.damage_session.share_percent(&b), 0.0);
    }

    #[test]
    fn damage_share_separates_hulls_even_within_one_polling_batch() {
        let mut app = EveLogApp::new(AppSettings::default());
        let now = timestamp_millis("2026.12.17 00:01:00").unwrap();
        let log = concat!(
            "[2026.12.17 00:00:50] (combat) 600 from Alpha[TST](Nightmare) - Mega Pulse Laser II - Hits\n",
            "[2026.12.17 00:00:55] (combat) 400 from Alpha[TST](Vargur) - 800mm Repeating Cannon II - Hits\n",
        );
        app.apply_new_events_at(&eve_log_parser::parse_text(log, None), now);
        assert_eq!(app.attackers.len(), 1);
        assert_eq!(app.attackers[0].ship.as_deref(), Some("Vargur"));
        let totals = &app.damage_session;
        let source = DamageSource::new(&app.attackers[0].key, app.attackers[0].ship.as_deref());
        assert_eq!(totals.total(), 1000.0);
        assert_eq!(totals.share_percent(&source), 40.0);
    }

    #[test]
    fn damage_share_resolves_pilot_only_hits_and_resets_on_new_log() {
        let mut app = EveLogApp::new(AppSettings::default());
        let now = timestamp_millis("2026.12.17 00:01:00").unwrap();
        for line in [
            "[2026.12.17 00:00:50] (combat) 100 from Alpha - Hits",
            "[2026.12.17 00:00:55] (combat) 300 from Alpha[TST](Nightmare) - Hits",
            "[2026.12.17 00:01:00] (combat) 100 from Alpha - Hits",
        ] {
            app.apply_new_events_at(&eve_log_parser::parse_text(line, None), now);
        }
        let source = DamageSource::new("Alpha", Some("Nightmare"));
        let totals = &app.damage_session;
        assert_eq!(totals.amount(&source), 500.0);
        assert_eq!(totals.share_percent(&source), 100.0);

        let path = std::env::temp_dir().join(format!("eve-damage-reset-{}.log", std::process::id()));
        std::fs::write(&path, "[2026.12.17 00:00:59] (combat) 999 from Alpha - Hits\n").unwrap();
        app.start_monitoring(path.clone());
        assert_eq!(app.damage_session.total(), 0.0);
        assert!(app.attackers.is_empty());
        assert!(app.tail.as_mut().unwrap().read_new_complete_lines().unwrap().is_none());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn damage_reset_settings_default_clamp_migrate_and_round_trip() {
        let old: AppSettings = serde_json::from_str(r#"{"semi_transparent":true}"#).unwrap();
        assert_eq!(EveLogApp::new(old).damage_reset_seconds, 60);
        let legacy: AppSettings = serde_json::from_str(r#"{"damage_window_seconds":45}"#).unwrap();
        assert_eq!(EveLogApp::new(legacy).damage_reset_seconds, 45);
        for (requested, expected) in [(0, 10), (10, 10), (90, 90), (300, 300), (600, 300)] {
            let app = EveLogApp::new(AppSettings {
                damage_reset_seconds: requested,
                ..AppSettings::default()
            });
            assert_eq!(app.damage_reset_seconds, expected);
            let restored: AppSettings = serde_json::from_str(
                &serde_json::to_string(&app.current_settings()).unwrap()
            ).unwrap();
            assert_eq!(restored.damage_reset_seconds, expected);
        }
    }

    #[test]
    fn damage_sort_orders_highest_first_and_preserves_activity_order_on_ties() {
        let mut app = EveLogApp::new(AppSettings::default());
        let now = timestamp_millis("2026.12.17 00:01:00").unwrap();
        let log = concat!(
            "[2026.12.17 00:01:00] (combat) 800 from Alpha[TST](Nightmare) - Mega Pulse Laser II - Hits\n",
            "[2026.12.17 00:01:00] (combat) 100 from Beta[TST](Vargur) - 800mm Repeating Cannon II - Hits\n",
            "[2026.12.17 00:01:00] (combat) 100 from Gamma[TST](Golem) - Cruise Missile Launcher II - Hits\n",
        );
        app.apply_new_events_at(&eve_log_parser::parse_text(log, None), now);
        let names = |app: &EveLogApp| app.visible_attackers().into_iter()
            .map(|attacker| attacker.pilot.clone()).collect::<Vec<_>>();
        let original = names(&app);
        assert_eq!(original, vec!["Gamma", "Beta", "Alpha"]);
        app.sort_by_damage = true;
        assert_eq!(names(&app), vec!["Alpha", "Gamma", "Beta"]);
        let restored: AppSettings = serde_json::from_str(&serde_json::to_string(&app.current_settings()).unwrap()).unwrap();
        assert!(restored.sort_by_damage);
        app.sort_by_damage = false;
        assert_eq!(names(&app), original);
        app.sort_by_damage = true;
        app.damage_session.expire(now + 60_000, app.damage_reset_seconds);
        assert_eq!(names(&app), original);
    }

    #[test]
    fn named_profiles_find_and_switch_logs_without_replaying_old_sessions() {
        use std::fs::FileTimes;
        use std::time::{SystemTime, UNIX_EPOCH};

        let root = std::env::temp_dir().join(format!(
            "eve-app-profiles-{}-{}", std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        let directory = root.join("Gamelogs");
        std::fs::create_dir_all(&directory).unwrap();
        let log = |filename: &str, character: &str, timestamp: &str, modified: u64| {
            let path = directory.join(filename);
            std::fs::write(&path, format!(
                "Gamelog\nListener: {character}\nSession Started: {timestamp}\n[{timestamp}] (combat) 100 from Enemy - Hits\n"
            )).unwrap();
            File::options().write(true).open(&path).unwrap().set_times(
                FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(modified))
            ).unwrap();
            path
        };
        let old = log("20261216_230000_123.txt", "Alpha Pilot", "2026.12.16 23:00:00", 100);
        let other = log("20261217_000000_456.txt", "Beta Pilot", "2026.12.17 00:00:00", 200);
        let default_store = SettingsStore::for_test(root.clone(), None);
        let mut default_app = EveLogApp::new_with_store(default_store.load(), default_store.clone(), 0);
        // The default profile stores the selected file's directory.
        default_app.select_log_file(other.clone());
        assert_eq!(default_store.load().log_directory.as_deref(), Some(directory.as_path()));

        let store = SettingsStore::for_test(root.clone(), Some("Alpha Pilot"));
        let launch = timestamp_millis("2026.12.17 00:01:00").unwrap();
        let settings = store.load();
        assert_eq!(settings.log_directory.as_deref(), Some(directory.as_path()));
        let mut app = EveLogApp::new_with_store(settings, store, launch);
        let wait_for = |app: &mut EveLogApp, path: &std::path::Path| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                app.poll_discovery();
                if app.tail.as_ref().is_some_and(|tail| tail.path.as_path() == path) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("Character log was not selected: {}", path.display());
        };
        wait_for(&mut app, &old);
        assert!(app.tail.as_mut().unwrap().read_new_complete_lines().unwrap().is_none());
        assert!(LogTail::open(other, Some("Alpha Pilot"), Some(launch)).is_err());

        // Combat from this new session is later than launch. Preserve the
        // initial hit even though discovery runs only every 15 seconds.
        let new = log("20261217_000120_123.txt", "Alpha Pilot", "2026.12.17 00:01:20", 300);
        app.discovery.reset(); // Skip the wall-clock wait in this test only.
        wait_for(&mut app, &new);
        let tail = app.tail.as_mut().unwrap();
        let text = tail.read_new_complete_lines().unwrap().unwrap();
        let report = eve_log_parser::parse_text(&text, None);
        assert_eq!(report.stats.incoming_damage_hp, 100.0);
        assert!(tail.read_new_complete_lines().unwrap().is_none());
        assert!(LogTail::open(new, Some("Alpha Pilot"), None).unwrap().read_new_complete_lines().unwrap().is_none());
        drop(app);
        drop(default_app);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn named_profile_without_config_searches_default_dirs() {
        use std::time::{SystemTime, UNIX_EPOCH};
        let root = std::env::temp_dir().join(format!("eve-default-discovery-{}-{}",
            std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        let directory = root.join("Documents/EVE/logs/Gamelogs");
        std::fs::create_dir_all(&directory).unwrap();
        let log = directory.join("alpha.txt");
        std::fs::write(&log, "Gamelog\nListener: Alpha Pilot\nSession Started: 2026.12.17 00:00:00\n").unwrap();
        let store = SettingsStore::for_test(root.clone(), Some("Alpha Pilot"));
        let settings = store.load();
        assert!(settings.log_directory.is_none());
        let mut app = EveLogApp::new_with_store(settings, store, utc_now_millis());
        app.default_log_directories = vec![root.join("missing"), directory];
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.tail.is_none() && Instant::now() < deadline {
            app.poll_discovery();
            std::thread::sleep(Duration::from_millis(10));
        }
        let expected = std::fs::canonicalize(log).unwrap();
        assert_eq!(app.tail.as_ref().map(|tail| tail.path.as_path()), Some(expected.as_path()));
        // Default discovery never replaces the explicit folder preference.
        assert!(app.current_settings().log_directory.is_none());
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn hotkey_and_focus_filter_settings_round_trip_and_migrate() {
        let old: AppSettings = serde_json::from_str(r#"{"semi_transparent":true}"#).unwrap();
        assert_eq!(old.hotkey, HotkeyConfig::default());
        assert!(!old.focus_only);
        assert!(old.auto_overlay);
        let app = EveLogApp::new(AppSettings {
            hotkey: HotkeyConfig::parse("Ctrl+Alt+F5").unwrap(),
            focus_only: true, auto_overlay: false, ..AppSettings::default()
        });
        let saved = serde_json::to_string(&app.current_settings()).unwrap();
        let restored: AppSettings = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored.hotkey.label(), "Ctrl+Alt+F5");
        assert!(restored.focus_only);
        assert!(!restored.auto_overlay);
        assert!(!app.overlay_mode.auto_overlay());
        assert!(app.overlay_mode.is_editing());
        assert_eq!(app.overlay_mode.seconds_left(Instant::now()), None);
    }

    #[test]
    fn focus_target_uses_profile_name_or_manual_log_listener() {
        let root = std::env::temp_dir().join(format!(
            "eve-focus-target-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("manual.log");
        std::fs::write(&path, "Gamelog\nListener: Alpha Pilot\nSession Started: 2026.12.17 00:01:00\n").unwrap();
        let mut default = EveLogApp::new(AppSettings::default());
        assert_eq!(default.focus_character(), None);
        default.start_monitoring(path);
        assert_eq!(default.focus_character(), Some("Alpha Pilot"));

        let store = SettingsStore::for_test(root.clone(), Some("Beta Pilot"));
        let named = EveLogApp::new_with_store(store.load(), store, 0);
        assert_eq!(named.focus_character(), Some("Beta Pilot"));
        drop(named);
        drop(default);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn settings_change_restarts_edit_timeout() {
        let mut app = EveLogApp::new(AppSettings::default());
        let start = Instant::now() - Duration::from_secs(6);
        app.overlay_mode = OverlayMode::editing(start);
        assert_eq!(app.overlay_mode.seconds_left(Instant::now()), Some(1));
        app.mark_settings_dirty();
        assert_eq!(app.overlay_mode.seconds_left(Instant::now()), Some(7));
        assert!(app.settings_dirty_since.is_some());
        app.settings_dirty_since = None;
    }

    #[test]
    fn movement_and_resize_restart_edit_timeout_but_unchanged_geometry_does_not() {
        let start = Instant::now();
        let mut app = EveLogApp::new(AppSettings::default());
        app.overlay_mode = OverlayMode::editing(start);
        let initial = WindowGeometry { position: Some([10.0, 20.0]), size: [220.0, 160.0] };
        app.observe_window_geometry(initial, start);
        app.observe_window_geometry(initial, start + Duration::from_secs(3));
        assert_eq!(app.overlay_mode.seconds_left(start + Duration::from_secs(3)), Some(4));
        let moved_at = start + Duration::from_secs(6);
        let moved = WindowGeometry { position: Some([30.0, 20.0]), ..initial };
        app.observe_window_geometry(moved, moved_at);
        assert_eq!(app.overlay_mode.seconds_left(moved_at), Some(7));
        let resized_at = moved_at + Duration::from_secs(6);
        let resized = WindowGeometry { size: [180.0, 140.0], ..moved };
        app.observe_window_geometry(resized, resized_at);
        assert_eq!(app.overlay_mode.seconds_left(resized_at), Some(7));
        assert!(!app.overlay_mode.expire(resized_at + Duration::from_secs(6)));
        assert!(app.overlay_mode.expire(resized_at + Duration::from_secs(7)));
        // Tests must not write to the real user preferences directory.
        app.pending_geometry = None;
        app.geometry_dirty_since = None;
    }

    #[test]
    fn position_reported_late_is_used_for_future_move_detection() {
        let start = Instant::now();
        let mut app = EveLogApp::new(AppSettings::default());
        app.overlay_mode = OverlayMode::editing(start);
        let initial = WindowGeometry { position: None, size: [220.0, 160.0] };
        app.observe_window_geometry(initial, start);
        let with_position = WindowGeometry { position: Some([10.0, 20.0]), ..initial };
        app.observe_window_geometry(with_position, start + Duration::from_secs(1));
        assert!(app.pending_geometry.is_none());
        let moved_at = start + Duration::from_secs(5);
        app.observe_window_geometry(WindowGeometry { position: Some([15.0, 25.0]), ..initial }, moved_at);
        assert_eq!(app.overlay_mode.seconds_left(moved_at), Some(7));
        app.pending_geometry = None;
        app.geometry_dirty_since = None;
    }

    #[test]
    fn outgoing_panel_settings_migrate_and_persist_independent_geometry() {
        let old: AppSettings = serde_json::from_str(r#"{"semi_transparent":true}"#).unwrap();
        assert!(!old.show_outgoing);
        assert!(!old.outgoing_newest_left);
        assert_eq!(old.outgoing_hit_palette, HitPalette::Rarity);
        assert!(old.windows_client_position.is_none());
        assert!(old.outgoing_window.windows_client_position.is_none());
        assert!(old.macos_client_position.is_none());
        assert!(old.outgoing_window.macos_client_position.is_none());
        let empty_path: AppSettings = serde_json::from_str(r#"{"log_directory":""}"#).unwrap();
        assert!(empty_path.normalized().log_directory.is_none());
        let app = EveLogApp::new(AppSettings {
            show_outgoing: true,
            outgoing_newest_left: true,
            outgoing_hit_palette: HitPalette::Amber,
            outgoing_window: OutgoingWindowSettings {
                position: Some([10.0, 20.0]),
                windows_client_position: Some([-1200, 240]),
                macos_client_position: None,
                size: [110.0, 26.0],
            },
            window_size: [240.0, 180.0],
            windows_client_position: Some([-1000, 200]),
            ..AppSettings::default()
        });
        let saved: AppSettings = serde_json::from_str(
            &serde_json::to_string(&app.current_settings()).unwrap()
        ).unwrap();
        assert!(saved.show_outgoing);
        assert!(saved.outgoing_newest_left);
        assert_eq!(saved.outgoing_hit_palette, HitPalette::Amber);
        assert_eq!(saved.outgoing_window.position, Some([10.0, 20.0]));
        assert_eq!(saved.outgoing_window.windows_client_position, Some([-1200, 240]));
        assert_eq!(saved.windows_client_position, Some([-1000, 200]));
        assert_eq!(saved.outgoing_window.size, [110.0, 26.0]);
        assert_eq!(saved.window_size, [240.0, 180.0]);
    }

    #[test]
    fn focus_hiding_overrides_opacity_without_changing_the_profile() {
        for enabled in [false, true] {
            for percent in [0, 28, 67, 100] {
                let app = EveLogApp::new(AppSettings {
                    semi_transparent: enabled,
                    transparency_percent: percent,
                    ..AppSettings::default()
                });
                let expected_visible = app.panel_alpha();
                assert_eq!(app.effective_panel_alpha(false), expected_visible);
                assert_eq!(app.effective_panel_alpha(true), 0);
                assert_eq!(app.effective_panel_alpha(false), expected_visible);
                let settings = app.current_settings();
                assert_eq!(settings.semi_transparent, enabled);
                assert_eq!(settings.transparency_percent, percent);
            }
        }
    }

    #[test]
    fn legacy_settings_keep_the_previous_transparency_level() {
        let old_json = r#"{"semi_transparent":true,"always_on_top":true,"window_size":[190.0,150.0]}"#;
        let settings: AppSettings = serde_json::from_str(old_json).unwrap();
        let app = EveLogApp::new(settings);
        assert_eq!(app.transparency_percent, DEFAULT_TRANSPARENCY_PERCENT);
        assert_eq!(app.background_alpha(), 184);
        assert_eq!(app.window_size, [190.0, 150.0]);
        assert!(app.always_on_top);
    }

    #[test]
    fn transparency_round_trip_and_toggle_preserve_selection() {
        let mut app = EveLogApp::new(AppSettings {
            semi_transparent: true,
            transparency_percent: 67,
            stale_window_minutes: 8.0,
            window_size: [200.0, 160.0],
            ..AppSettings::default()
        });
        assert_eq!(app.background_alpha(), 84);
        app.semi_transparent = false;
        assert_eq!(app.background_alpha(), 255);
        assert_eq!(app.transparency_percent, 67);
        let json = serde_json::to_string(&app.current_settings()).unwrap();
        let restored: AppSettings = serde_json::from_str(&json).unwrap();
        let mut restored_app = EveLogApp::new(restored);
        assert!(!restored_app.semi_transparent);
        assert_eq!(restored_app.transparency_percent, 67);
        assert_eq!(restored_app.stale_window_minutes, 8.0);
        assert_eq!(restored_app.window_size, [200.0, 160.0]);
        restored_app.semi_transparent = true;
        assert_eq!(restored_app.background_alpha(), 84);
    }

    #[test]
    fn transparency_range_is_clamped_and_monotonic() {
        assert_eq!(background_alpha(true, 0), 255);
        assert_eq!(background_alpha(true, 90), 26);
        assert_eq!(background_alpha(false, 90), 255);
        assert_eq!(background_alpha(true, 100), 0);
        assert_eq!(background_alpha(false, 100), 255);
        let app = EveLogApp::new(AppSettings {
            semi_transparent: true,
            transparency_percent: 255,
            ..AppSettings::default()
        });
        assert_eq!(app.transparency_percent, MAX_TRANSPARENCY_PERCENT);
        assert_eq!(app.background_alpha(), 0);
        for percent in 1..=MAX_TRANSPARENCY_PERCENT {
            assert!(background_alpha(true, percent) <= background_alpha(true, percent - 1));
        }
    }

    #[test]
    fn fully_transparent_value_is_persisted_and_restored() {
        let mut app = EveLogApp::new(AppSettings {
            semi_transparent: true,
            transparency_percent: 100,
            ..AppSettings::default()
        });
        assert_eq!(app.background_alpha(), 0);
        app.semi_transparent = false;
        let saved = serde_json::to_string(&app.current_settings()).unwrap();
        let mut restored = EveLogApp::new(serde_json::from_str(&saved).unwrap());
        assert_eq!(restored.transparency_percent, 100);
        assert_eq!(restored.background_alpha(), 255);
        restored.semi_transparent = true;
        assert_eq!(restored.background_alpha(), 0);
        assert_eq!(restored.panel_alpha(), if cfg!(target_os = "windows") { 1 } else { 0 });
    }

    #[test]
    fn macos_content_positions_round_trip_and_invalid_positions_are_discarded() {
        let settings = AppSettings {
            macos_client_position: Some([-1220.5, 58.0]),
            outgoing_window: OutgoingWindowSettings {
                macos_client_position: Some([100.5, -200.0]),
                ..OutgoingWindowSettings::default()
            },
            ..AppSettings::default()
        };
        let app = EveLogApp::new(settings);
        let saved: AppSettings = serde_json::from_str(
            &serde_json::to_string(&app.current_settings()).unwrap()
        ).unwrap();
        assert_eq!(saved.macos_client_position, Some([-1220.5, 58.0]));
        assert_eq!(saved.outgoing_window.macos_client_position, Some([100.5, -200.0]));
        let mut bad = saved;
        bad.macos_client_position = Some([f32::NAN, 1.0]);
        bad.outgoing_window.macos_client_position = Some([1.0, f32::INFINITY]);
        let normalized = bad.normalized();
        assert!(normalized.macos_client_position.is_none());
        assert!(normalized.outgoing_window.macos_client_position.is_none());
    }

    #[test]
    fn compact_window_dimensions_survive_settings_round_trip() {
        let settings = AppSettings {
            window_size: [190.0, 150.0],
            window_position: Some([50.0, 100.0]),
            always_on_top: true,
            semi_transparent: true,
            ..AppSettings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let restored: AppSettings = serde_json::from_str(&json).unwrap();
        let restored = restored.normalized();
        assert_eq!(restored.window_size, [190.0, 150.0]);
        assert_eq!(restored.window_position, Some([50.0, 100.0]));
        assert!(restored.always_on_top && restored.semi_transparent);
    }

    #[test]
    fn missing_position_does_not_prevent_size_persistence() {
        let a = WindowGeometry { position: None, size: [190.0, 150.0] };
        let b = WindowGeometry { position: Some([20.0, 30.0]), size: [190.0, 150.0] };
        assert!(geometry_approximately_equal(a, b));
        let resized = WindowGeometry { position: None, size: [180.0, 140.0] };
        assert!(!geometry_approximately_equal(a, resized));
        let mut app = EveLogApp::new(AppSettings {
            window_position: Some([20.0, 30.0]), ..AppSettings::default()
        });
        app.remember_geometry(resized);
        assert_eq!(app.window_position, Some([20.0, 30.0]));
        assert_eq!(app.window_size, [180.0, 140.0]);
    }

    #[test]
    fn log_tail_starts_at_eof_and_reads_only_appended_lines() {
        use std::io::Write;
        let path = std::env::temp_dir().join(format!(
            "eve-weapon-intel-tail-test-{}.log",
            std::process::id()
        ));
        {
            let mut file = File::create(&path).unwrap();
            writeln!(file, "old log line").unwrap();
        }

        let mut tail = LogTail::open_at_end(path.clone()).unwrap();
        assert!(tail.read_new_complete_lines().unwrap().is_none());

        {
            let mut file = File::options().append(true).open(&path).unwrap();
            writeln!(file, "new combat line").unwrap();
        }

        assert_eq!(
            tail.read_new_complete_lines().unwrap().as_deref(),
            Some("new combat line\n")
        );

        {
            let mut file = File::options().append(true).open(&path).unwrap();
            write!(file, "split line").unwrap();
        }
        assert!(tail.read_new_complete_lines().unwrap().is_none());
        {
            let mut file = File::options().append(true).open(&path).unwrap();
            writeln!(file).unwrap();
        }
        assert_eq!(
            tail.read_new_complete_lines().unwrap().as_deref(),
            Some("split line\n")
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn reversed_and_optional_actor_fields() {
        let actor = parse_actor_identity("Alpha / Vargur");
        assert_eq!(actor.pilot, "Alpha");
        assert_eq!(actor.ship.as_deref(), Some("Vargur"));
        let actor = parse_actor_identity("Alpha [TST] (Nightmare)");
        assert_eq!(actor.pilot, "Alpha");
        assert_eq!(actor.ship.as_deref(), Some("Nightmare"));
        let actor = parse_actor_identity("Alpha (Vargur)");
        assert_eq!(actor.pilot, "Alpha");
        assert_eq!(actor.ship.as_deref(), Some("Vargur"));
    }

    #[test]
    fn localized_weapon_families_without_sde() {
        assert_eq!(classify_weapon("800-мм автопушка II").0, "Autocannon");
        assert_eq!(classify_weapon("Скорострельная пусковая установка тяжёлых ракет II").0, "Rapid Heavy launcher");
        assert_eq!(classify_weapon("Тяжёлая ракета Inferno").0, "Heavy missile ammunition");
        assert_eq!(classify_weapon("パルスレーザー II").0, "Pulse laser");
        assert_eq!(classify_module("Средний нейтрализатор энергии"), "Energy neutralizer");
    }

    #[test]
    fn incoming_warp_only_when_target_is_local() {
        let report = eve_log_parser::parse_text(
            "Listener: Local Pilot\n[2026.12.16 12:00:00] (combat) Warp scramble attempt from Alpha to Local Pilot\n[2026.12.16 12:00:00] (combat) Warp disruption attempt from Beta to Another Pilot\n",
            None,
        );
        let updates = build_attacker_updates(&report);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].pilot, "Alpha");
        assert_eq!(updates[0].items[0].class_name, "Warp scrambler");
    }

    #[test]
    fn utf16_tail_does_not_replay_and_buffers_partial_code_unit() {
        use std::io::Write;
        let path = std::env::temp_dir().join(format!("eve-weapon-intel-utf16-test-{}.log", std::process::id()));
        let mut initial = vec![0xff, 0xfe];
        for unit in "Listener: Local Pilot\nold log\n".encode_utf16() { initial.extend_from_slice(&unit.to_le_bytes()); }
        std::fs::write(&path, initial).unwrap();
        let mut tail = LogTail::open_at_end(path.clone()).unwrap();
        assert_eq!(tail.listener.as_deref(), Some("Local Pilot"));
        assert!(tail.read_new_complete_lines().unwrap().is_none());
        let mut appended = Vec::new();
        for unit in "новая запись\n".encode_utf16() { appended.extend_from_slice(&unit.to_le_bytes()); }
        let split = appended.len() - 1;
        let mut file = File::options().append(true).open(&path).unwrap();
        file.write_all(&appended[..split]).unwrap();
        assert!(tail.read_new_complete_lines().unwrap().is_none());
        file.write_all(&appended[split..]).unwrap();
        assert_eq!(tail.read_new_complete_lines().unwrap().as_deref(), Some("новая запись\n"));
        drop(file);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn parses_actor_with_ship_and_pilot() {
        let actor = parse_actor_identity("ExampleAlpha[TSTA](Nightmare)");
        assert_eq!(actor.pilot, "ExampleAlpha");
        assert_eq!(actor.ship.as_deref(), Some("Nightmare"));
    }

    fn test_attacker(name: &str, age_secs: u64, priority_order: u64) -> AttackerSummary {
        AttackerSummary {
            key: name.to_lowercase(),
            pilot: name.to_owned(),
            ship: Some("Test Ship".to_owned()),
            is_npc: false,
            last_seen: Instant::now() - Duration::from_secs(age_secs),
            priority_order,
            items: Vec::new(),
        }
    }

    #[test]
    fn attacker_header_appends_compact_timer_after_pilot() {
        let mut attacker = test_attacker("Alpha", 12, 1);
        attacker.ship = Some("Nightmare".to_owned());
        for size in [[180.0, 140.0], [520.0, 500.0]] {
            let density = UiDensity::from_size(size);
            let header = attacker_header(&attacker, 12, Color32::WHITE, density);
            assert_eq!(header.text, "Nightmare — Alpha · 12s");
            assert_eq!(header.sections.len(), 2);
            assert!(header.sections[0].format.font_id.size > header.sections[1].format.font_id.size);
        }
        attacker.ship = None;
        let header = attacker_header(&attacker, 65, Color32::WHITE, UiDensity::from_size([180.0, 140.0]));
        assert_eq!(header.text, "Alpha · 1m 05s");
    }

    #[test]
    fn compact_timer_and_activity_boundaries() {
        assert_eq!(format_age(0), "0s");
        assert_eq!(format_age(59), "59s");
        assert_eq!(format_age(60), "1m 00s");
        assert_eq!(format_age(300), "5m 00s");
        assert_eq!(activity_bucket(15), 0);
        assert_eq!(activity_bucket(16), 1);
        assert_eq!(activity_bucket(60), 1);
        assert_eq!(activity_bucket(61), 2);
        assert_ne!(activity_style(0), activity_style(61));
    }

    #[test]
    fn same_activity_tier_keeps_priority_order_not_latest_hit_order() {
        let mut attackers = vec![
            test_attacker("First", 2, 10),
            test_attacker("Second", 1, 5),
        ];

        sort_attackers_by_activity(&mut attackers);
        assert_eq!(attackers[0].pilot, "First");
        assert_eq!(attackers[1].pilot, "Second");
    }

    #[test]
    fn brighter_activity_tier_is_always_above_lower_tier() {
        let mut attackers = vec![
            test_attacker("Older but pinned", 30, 100),
            test_attacker("Fresh", 2, 1),
        ];

        sort_attackers_by_activity(&mut attackers);
        assert_eq!(attackers[0].pilot, "Fresh");
        assert_eq!(attackers[1].pilot, "Older but pinned");
    }

    #[test]
    fn classifies_weapon_families() {
        assert_eq!(classify_weapon("Mega Pulse Laser II").0, "Pulse laser");
        assert_eq!(classify_weapon("1400mm Howitzer Artillery II").0, "Artillery");
        assert_eq!(classify_weapon("800mm Repeating Cannon II").0, "Autocannon");
        assert!(classify_weapon("Caldari Navy Inferno Heavy Missile").1.is_some());
        assert!(classify_weapon("Rapid Heavy Missile Launcher II").1.is_none());
    }
}
