use eframe::egui::{self, Color32, RichText};
use crate::ui_layout::{normalize_window_size, scaled_style, UiDensity, DEFAULT_WINDOW_SIZE};
use eve_log_parser::{parse_reader, canonical_type_name, is_ship_name, locale, encoding::LogEncoding, Direction, ParseReport, ParsedEvent, Perspective, WarpAction};
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(300);
const RECENT_BRIGHT_SECS: u64 = 15;
const RECENT_ACTIVE_SECS: u64 = 60;
const DEFAULT_TRANSPARENCY_PERCENT: u8 = 28;
const MAX_TRANSPARENCY_PERCENT: u8 = 90;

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
    pub always_on_top: bool,
    pub semi_transparent: bool,
    pub transparency_percent: u8,
    pub stale_window_minutes: f32,
    pub window_position: Option<[f32; 2]>,
    pub window_size: [f32; 2],
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            always_on_top: false,
            semi_transparent: false,
            transparency_percent: DEFAULT_TRANSPARENCY_PERCENT,
            stale_window_minutes: 5.0,
            window_position: None,
            window_size: DEFAULT_WINDOW_SIZE,
        }
    }
}

impl AppSettings {
    pub fn load() -> Self {
        let Some(path) = settings_path() else {
            return Self::default();
        };

        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .unwrap_or_default()
            .normalized()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = settings_path() else {
            return Ok(());
        };

        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let contents = serde_json::to_vec_pretty(self)
            .map_err(std::io::Error::other)?;
        std::fs::write(path, contents)
    }

    fn normalized(mut self) -> Self {
        if !self.stale_window_minutes.is_finite() {
            self.stale_window_minutes = 5.0;
        }
        self.stale_window_minutes = self.stale_window_minutes.clamp(1.0, 15.0);
        self.transparency_percent = self.transparency_percent.min(MAX_TRANSPARENCY_PERCENT);

        self.window_size = normalize_window_size(self.window_size);

        if let Some(position) = self.window_position {
            if !position[0].is_finite() || !position[1].is_finite() {
                self.window_position = None;
            }
        }

        self
    }
}

fn settings_path() -> Option<std::path::PathBuf> {
    directories::ProjectDirs::from("com", "eveweaponintel", "EVE Weapon Intel")
        .map(|directories| directories.config_dir().join("settings.json"))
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
}

#[derive(Clone, Debug)]
struct AttackerSummary {
    key: String,
    pilot: String,
    ship: Option<String>,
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
        if let Some(existing) = self.items.iter_mut().find(|existing| {
            existing.kind == item.kind && existing.name.eq_ignore_ascii_case(&item.name)
        }) {
            if existing.class_name.is_empty() {
                existing.class_name = item.class_name;
            }
            if existing.note.is_none() {
                existing.note = item.note;
            }
        } else {
            self.items.push(item);
        }

        self.items.sort_by(|a, b| {
            kind_rank(a.kind)
                .cmp(&kind_rank(b.kind))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
    }
}

#[derive(Default)]
struct AttackerAccumulator {
    key: String,
    pilot: String,
    ship: Option<String>,
    items: Vec<ThreatItem>,
}

impl AttackerAccumulator {
    fn from_identity(identity: &ActorIdentity) -> Self {
        Self {
            key: identity.key.clone(),
            pilot: identity.pilot.clone(),
            ship: identity.ship.clone(),
            ..Default::default()
        }
    }

    fn add_item(&mut self, item: ThreatItem) {
        if let Some(existing) = self.items.iter_mut().find(|existing| {
            existing.kind == item.kind && existing.name.eq_ignore_ascii_case(&item.name)
        }) {
            if existing.class_name.is_empty() {
                existing.class_name = item.class_name;
            }
            if existing.note.is_none() {
                existing.note = item.note;
            }
        } else {
            self.items.push(item);
        }
    }

    fn into_summary(self, now: Instant) -> AttackerSummary {
        let mut items = self.items;
        items.sort_by(|a, b| {
            kind_rank(a.kind)
                .cmp(&kind_rank(b.kind))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        AttackerSummary {
            key: self.key,
            pilot: self.pilot,
            ship: self.ship,
            last_seen: now,
            priority_order: 0,
            items,
        }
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
}

impl LogTail {
    fn open_at_end(path: PathBuf) -> io::Result<Self> {
        let mut file = File::open(&path)?;
        // Inspect only the header for encoding and listener; never replay combat.
        let mut prefix = vec![0u8; 2048];
        let count = file.read(&mut prefix)?;
        prefix.truncate(count);
        let encoding = LogEncoding::detect(&prefix);
        let listener = encoding.decode(&prefix).lines()
            .take_while(|line| !line.trim_start().starts_with('['))
            .find_map(|line| {
                let plain = eve_log_parser::strip_markup(line);
                locale_header_listener(&plain)
            });
        let offset = file.seek(SeekFrom::End(0))?;
        let skip_initial_byte = encoding != LogEncoding::Utf8 && offset % 2 != 0;
        Ok(Self { path, offset, pending: Vec::new(), encoding, listener, skip_initial_byte, encoding_pending: offset == 0 })
    }

    fn read_new_complete_lines(&mut self) -> io::Result<Option<String>> {
        let mut file = File::open(&self.path)?;
        let current_len = file.metadata()?.len();

        // If EVE truncates/recreates the file, start at its new end rather
        // than replaying anything already present in the replacement file.
        if current_len < self.offset {
            let replacement = Self::open_at_end(self.path.clone())?;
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

fn locale_header_listener(line: &str) -> Option<String> {
    eve_log_parser::locale::listener_header(line).map(str::to_owned)
}

pub struct EveLogApp {
    tail: Option<LogTail>,
    attackers: Vec<AttackerSummary>,
    error: Option<String>,
    stale_window_minutes: f32,
    always_on_top: bool,
    semi_transparent: bool,
    transparency_percent: u8,
    next_priority_order: u64,
    last_poll: Instant,
    waiting_for_new_lines: bool,
    unrecognized_recent: bool,
    apply_startup_window_settings: bool,
    window_position: Option<[f32; 2]>,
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
        let settings = settings.normalized();
        Self {
            tail: None,
            attackers: Vec::new(),
            error: None,
            stale_window_minutes: settings.stale_window_minutes,
            always_on_top: settings.always_on_top,
            semi_transparent: settings.semi_transparent,
            transparency_percent: settings.transparency_percent,
            next_priority_order: 0,
            last_poll: Instant::now(),
            waiting_for_new_lines: false,
            unrecognized_recent: false,
            apply_startup_window_settings: true,
            window_position: settings.window_position,
            window_size: settings.window_size,
            last_observed_geometry: None,
            pending_geometry: None,
            geometry_dirty_since: None,
            settings_dirty_since: None,
            base_style: None,
            applied_ui_scale: None,
        }
    }

    fn current_settings(&self) -> AppSettings {
        AppSettings {
            always_on_top: self.always_on_top,
            semi_transparent: self.semi_transparent,
            transparency_percent: self.transparency_percent,
            stale_window_minutes: self.stale_window_minutes,
            window_position: self.window_position,
            window_size: self.window_size,
        }
    }

    fn save_settings_now(&mut self) {
        self.settings_dirty_since = None;
        if let Err(error) = self.current_settings().save() {
            eprintln!("Could not save EVE Weapon Intel settings: {error}");
        }
    }

    fn background_alpha(&self) -> u8 {
        background_alpha(self.semi_transparent, self.transparency_percent)
    }

    fn draw_transparency_controls(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        density: UiDensity,
    ) {
        ui.horizontal(|ui| {
            let label = if density.compact { "Transparent" } else { "Semi-transparent" };
            if ui.checkbox(&mut self.semi_transparent, label)
                .on_hover_text("Semi-transparent window").changed() {
                self.save_settings_now();
                ctx.request_repaint();
            }

            ui.spacing_mut().slider_width = density.points(64.0).max(36.0);
            let slider = egui::Slider::new(
                &mut self.transparency_percent,
                0..=MAX_TRANSPARENCY_PERCENT,
            ).suffix("%");
            let response = ui.add_enabled(self.semi_transparent, slider)
                .on_hover_text("Background transparency: 0% opaque, 90% most transparent");
            if response.changed() {
                self.mark_settings_dirty();
                ctx.request_repaint();
            }
        });
    }

    fn mark_settings_dirty(&mut self) {
        self.settings_dirty_since = Some(Instant::now());
    }

    fn track_window_geometry(&mut self, ctx: &egui::Context) {
        let (outer_rect, inner_rect) =
            ctx.input(|input| (input.viewport().outer_rect, input.viewport().inner_rect));

        // Some compositors expose the drawable size but not the absolute
        // window position. Preserve the size even on those platforms.
        let rect = inner_rect.unwrap_or_else(|| ctx.screen_rect());
        let size = [rect.width(), rect.height()];
        if !size.iter().all(|value| value.is_finite() && *value > 0.0) {
            return;
        }
        let position = outer_rect
            .map(|rect| [rect.min.x, rect.min.y])
            .filter(|value| value.iter().all(|coordinate| coordinate.is_finite()));
        let geometry = WindowGeometry { position, size };

        if let Some(previous) = self.last_observed_geometry {
            if !geometry_approximately_equal(geometry, previous) {
                self.pending_geometry = Some(geometry);
                self.geometry_dirty_since = Some(Instant::now());
            }
        }
        self.last_observed_geometry = Some(geometry);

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

    fn remember_geometry(&mut self, geometry: WindowGeometry) {
        if let Some(position) = geometry.position {
            self.window_position = Some(position);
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
        let selected = rfd::FileDialog::new()
            .set_title("Select the active EVE Online Gamelog")
            .add_filter("EVE Gamelog", &["txt", "log"])
            .pick_file();

        if let Some(path) = selected {
            self.start_monitoring(path);
        }
    }

    fn start_monitoring(&mut self, path: PathBuf) {
        self.attackers.clear();
        self.next_priority_order = 0;
        self.error = None;
        self.waiting_for_new_lines = true;
        self.unrecognized_recent = false;

        match LogTail::open_at_end(path.clone()) {
            Ok(tail) => {
                self.tail = Some(tail);
                self.last_poll = Instant::now();
            }
            Err(error) => {
                self.tail = None;
                self.waiting_for_new_lines = false;
                self.error = Some(format!("Could not open log: {error}"));
            }
        }
    }

    fn poll_log(&mut self) {
        if self.last_poll.elapsed() < POLL_INTERVAL {
            return;
        }
        self.last_poll = Instant::now();

        if self.tail.is_none() {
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
                        if report.listener.is_none() {
                            report.listener = self.tail.as_ref().and_then(|tail| tail.listener.clone());
                        }
                        if report.stats.combat_lines > 0 {
                            self.unrecognized_recent = report.stats.unparsed_combat_lines > 0
                                && report.stats.parsed_combat_lines == 0;
                        }
                        self.apply_new_events(&report);
                        self.waiting_for_new_lines = false;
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

        self.expire_old_attackers();
    }

    fn apply_new_events(&mut self, report: &ParseReport) {
        let mut updates = build_attacker_updates(report);
        // Keep new attackers deterministic when several first appear in one read batch.
        updates.sort_by(|a, b| a.pilot.to_lowercase().cmp(&b.pilot.to_lowercase()));

        for mut update in updates {
            if let Some(index) = self.attackers.iter().position(|item| item.key == update.key) {
                let old_bucket = activity_bucket(self.attackers[index].last_seen.elapsed().as_secs());
                let should_promote = old_bucket > 0;

                self.attackers[index].last_seen = update.last_seen;
                if let Some(ship) = update.ship {
                    if self.attackers[index].ship.as_ref().is_some_and(|old| old != &ship) {
                        self.attackers[index].items.clear();
                    }
                    self.attackers[index].ship = Some(ship);
                }
                for item in update.items {
                    self.attackers[index].add_item(item);
                }

                // An attacker moves forward only when it re-enters the brightest activity tier.
                // Repeated hits while already in that tier do not change its relative position.
                if should_promote {
                    self.next_priority_order = self.next_priority_order.saturating_add(1);
                    self.attackers[index].priority_order = self.next_priority_order;
                }
            } else {
                self.next_priority_order = self.next_priority_order.saturating_add(1);
                update.priority_order = self.next_priority_order;
                self.attackers.push(update);
            }
        }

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

    fn visible_attackers(&self) -> Vec<&AttackerSummary> {
        let expiry = Duration::from_secs((self.stale_window_minutes * 60.0).round() as u64);
        self.attackers
            .iter()
            .filter(|attacker| attacker.last_seen.elapsed() <= expiry)
            .collect()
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
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_log();
        self.track_window_geometry(ctx);
        self.flush_debounced_settings();
        let density = self.update_ui_density(ctx);

        if self.apply_startup_window_settings {
            let level = if self.always_on_top {
                egui::WindowLevel::AlwaysOnTop
            } else {
                egui::WindowLevel::Normal
            };
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
            self.apply_startup_window_settings = false;
        }

        let panel_alpha = self.background_alpha();
        let panel_fill = Color32::from_rgba_unmultiplied(3, 3, 5, panel_alpha);

        egui::TopBottomPanel::top("controls")
            .frame(egui::Frame::default().fill(panel_fill).inner_margin(density.margin(2.0)))
            .show(ctx, |ui| {
                if density.compact {
                    ui.spacing_mut().slider_width = density.points(64.0).max(36.0);
                }
                // At small widths use an explicit extra row, rather than
                // letting the checkbox/slider pair overflow the wrapped row.
                let transparency_fits_inline = ui.available_width() >= density.points(610.0);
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

                    let top_label = if density.compact { "On top" } else { "Always on top" };
                    if ui.checkbox(&mut self.always_on_top, top_label)
                        .on_hover_text("Always on top").changed() {
                        let level = if self.always_on_top {
                            egui::WindowLevel::AlwaysOnTop
                        } else {
                            egui::WindowLevel::Normal
                        };
                        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
                        self.save_settings_now();
                    }

                    if transparency_fits_inline {
                        self.draw_transparency_controls(ui, ctx, density);
                    }
                });
                if !transparency_fits_inline {
                    self.draw_transparency_controls(ui, ctx, density);
                }
            });

        let panel_alpha = self.background_alpha();
        egui::CentralPanel::default()
            .frame(egui::Frame::default()
                .fill(Color32::from_rgba_unmultiplied(3, 3, 5, panel_alpha))
                .inner_margin(density.margin(2.0)))
            .show(ctx, |ui| {
                if let Some(error) = &self.error {
                    ui.add(egui::Label::new(
                        RichText::new(error).color(Color32::from_rgb(255, 120, 120))
                    ).wrap());
                    return;
                }

                if self.tail.is_none() {
                    let hint = if density.compact { "Open the active Gamelog." } else {
                        "Select the active Gamelog to start monitoring new entries."
                    };
                    ui.add(egui::Label::new(
                        RichText::new(hint).color(Color32::from_gray(150))
                    ).wrap());
                    return;
                }

                let attackers = self.visible_attackers();
                if attackers.is_empty() {
                    let message = if self.waiting_for_new_lines {
                        "Waiting for new combat records…"
                    } else if self.unrecognized_recent {
                        "Unrecognized combat records — check log format"
                    } else {
                        "No recent hostile fire"
                    };
                    ui.add(egui::Label::new(
                        RichText::new(message).color(Color32::from_gray(150))
                    ).wrap());
                    return;
                }

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for attacker in attackers {
                            draw_attacker(ui, attacker, panel_alpha, density);
                            ui.add_space(density.points(3.0));
                        }
                    });
            });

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
            ui.add(egui::Label::new(attacker_header(attacker, age, title_color, density)).wrap())
                .on_hover_text("Time since the last hostile event from this pilot");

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
                    RichText::new(format!("{icon} {}", item.name))
                        .strong()
                        .color(Color32::from_rgb(236, 236, 236))
                ).wrap());
                // The exact item is all that is shown by default. Keep the
                // broader classification available on demand, without a row.
                if !item.class_name.is_empty() {
                    response.on_hover_text(item.class_name.as_str());
                }
                // Preserve genuine uncertainty (e.g. ammo alone cannot
                // identify the launcher). This is not a duplicate category.
                if let Some(note) = &item.note {
                    ui.add(egui::Label::new(
                        RichText::new(note.as_str())
                            .color(Color32::from_rgb(206, 181, 112))
                            .small()
                    ).wrap());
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

fn build_attacker_updates(report: &ParseReport) -> Vec<AttackerSummary> {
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

    let now = Instant::now();
    let mut grouped: HashMap<String, AttackerAccumulator> = HashMap::new();

    for event in &report.events {
        match event {
            ParsedEvent::Damage {
                direction: Direction::Incoming,
                counterparty,
                weapon,
                ..
            } => {
                let mut identity = parse_actor_identity(counterparty);
                if identity.ship.is_none() {
                    identity.ship = ship_by_pilot.get(&identity.key).cloned();
                }

                let entry = grouped
                    .entry(identity.key.clone())
                    .or_insert_with(|| AttackerAccumulator::from_identity(&identity));

                if entry.ship.is_none() {
                    entry.ship = identity.ship;
                }

                if let Some(weapon_name) = weapon.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                    let (class_name, note) = classify_weapon(weapon_name);
                    entry.add_item(ThreatItem {
                        name: weapon_name.to_owned(),
                        class_name,
                        note,
                        kind: ThreatItemKind::Weapon,
                    });
                }
            }
            ParsedEvent::EnergyEffect {
                perspective: Perspective::Incoming,
                counterparty,
                module,
                ..
            } => {
                let mut identity = parse_actor_identity(counterparty);
                if identity.ship.is_none() {
                    identity.ship = ship_by_pilot.get(&identity.key).cloned();
                }

                let entry = grouped
                    .entry(identity.key.clone())
                    .or_insert_with(|| AttackerAccumulator::from_identity(&identity));

                if entry.ship.is_none() {
                    entry.ship = identity.ship;
                }

                entry.add_item(ThreatItem {
                    name: module.clone(),
                    class_name: classify_module(module),
                    note: None,
                    kind: ThreatItemKind::Module,
                });
            }
            ParsedEvent::WarpAttempt { action, source, target, .. } => {
                let target_identity = parse_actor_identity(target);
                let is_local = locale::is_self_actor(target) || locale::is_self_actor(&target_identity.pilot)
                    || report.listener.as_ref().is_some_and(|listener| listener.to_lowercase() == target_identity.key);
                let mut identity = parse_actor_identity(source);
                if is_local && !locale::is_self_actor(&identity.pilot)
                    && !report.listener.as_ref().is_some_and(|listener| listener.to_lowercase() == identity.key) {
                    if identity.ship.is_none() { identity.ship = ship_by_pilot.get(&identity.key).cloned(); }
                    let entry = grouped.entry(identity.key.clone())
                        .or_insert_with(|| AttackerAccumulator::from_identity(&identity));
                    if entry.ship.is_none() { entry.ship = identity.ship; }
                    let class_name = match action {
                        WarpAction::ScrambleAttempt => "Warp scrambler",
                        WarpAction::DisruptionAttempt => "Warp disruptor",
                    };
                    entry.add_item(ThreatItem {
                        name: format!("{class_name} attempt"),
                        class_name: class_name.into(),
                        note: Some("Exact module model is not logged.".into()),
                        kind: ThreatItemKind::Module,
                    });
                }
            }
            _ => {}
        }
    }

    grouped
        .into_values()
        .map(|accumulator| accumulator.into_summary(now))
        .collect()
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
                key: pilot.to_lowercase(), pilot: pilot.to_owned(), ship: Some(ship.to_owned()),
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
            };
        }
    }

    ActorIdentity {
        key: value.to_lowercase(),
        pilot: value.to_owned(),
        ship: None,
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
        let app = EveLogApp::new(AppSettings {
            semi_transparent: true,
            transparency_percent: 255,
            ..AppSettings::default()
        });
        assert_eq!(app.transparency_percent, MAX_TRANSPARENCY_PERCENT);
        assert_eq!(app.background_alpha(), 26);
        for percent in 1..=MAX_TRANSPARENCY_PERCENT {
            assert!(background_alpha(true, percent) <= background_alpha(true, percent - 1));
        }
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
