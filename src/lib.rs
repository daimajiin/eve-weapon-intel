//! EVE Online Gamelog parser with structural and localized recognizers.
//!
//! The parser is deliberately separated into small recognizers. Future log
//! variants should be added as another recognizer/adapter instead of changing
//! the normalized event model.

use regex::Regex;
use serde::Serialize;
use std::io::{self, BufRead};

pub mod encoding;
pub mod locale;
mod type_catalog;
pub use type_catalog::{canonical_type_name, is_ship_name, is_npc_name, is_turret_name};
use std::sync::OnceLock;

pub const PARSER_VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_UNPARSED_SAMPLES: usize = 200;

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Incoming,
    Outgoing,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Perspective {
    Incoming,
    Outgoing,
    Unknown,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WeaponSource {
    ExplicitInLog,
    InferredFromDroneName,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ParsedEvent {
    Damage {
        timestamp: String,
        direction: Direction,
        /// Incoming: attacker (drone owner where the log names one).
        /// Outgoing: target.
        counterparty: String,
        weapon: Option<String>,
        weapon_source: Option<WeaponSource>,
        /// None means this log notification did not include a numeric value.
        amount: Option<f64>,
        quality: Option<String>,
    },
    EnergyEffect {
        timestamp: String,
        action: EnergyAction,
        /// Derived from the original EVE message color when that color is known.
        /// Unknown is retained rather than guessing when markup is absent/changed.
        perspective: Perspective,
        /// The ship/pilot printed in the notification. Its role depends on the
        /// notification and perspective; this field intentionally stays neutral.
        counterparty: String,
        module: String,
        amount_gj: f64,
        color: Option<String>,
    },
    WarpAttempt {
        timestamp: String,
        action: WarpAction,
        source: String,
        target: String,
    },
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EnergyAction {
    EnergyNeutralized,
    EnergyDrained,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WarpAction {
    ScrambleAttempt,
    DisruptionAttempt,
}

#[derive(Clone, Debug, Serialize)]
pub struct UnparsedCombatLine {
    pub line_number: usize,
    pub timestamp: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ParseStats {
    pub total_lines: usize,
    pub combat_lines: usize,
    pub parsed_combat_lines: usize,
    pub unparsed_combat_lines: usize,
    pub incoming_damage_events: usize,
    pub outgoing_damage_events: usize,
    pub incoming_damage_hp: f64,
    pub outgoing_damage_hp: f64,
    pub damage_without_numeric_amount: usize,
    pub energy_effect_events: usize,
    pub incoming_energy_effects: usize,
    pub outgoing_energy_effects: usize,
    pub energy_effects_with_unknown_direction: usize,
    pub warp_scramble_attempts: usize,
    pub warp_disruption_attempts: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct ParseReport {
    pub parser_version: String,
    pub source: Option<String>,
    pub listener: Option<String>,
    pub session_started: Option<String>,
    pub stats: ParseStats,
    pub events: Vec<ParsedEvent>,
    /// A bounded sample of unrecognized combat lines, useful when adding a
    /// parser adapter for a new EVE notification format.
    pub unparsed_samples: Vec<UnparsedCombatLine>,
}

impl ParseReport {
    fn new(source: Option<String>) -> Self {
        Self {
            parser_version: PARSER_VERSION.to_owned(),
            source,
            listener: None,
            session_started: None,
            stats: ParseStats::default(),
            events: Vec::new(),
            unparsed_samples: Vec::new(),
        }
    }

    fn record_event(&mut self, event: ParsedEvent) {
        self.stats.parsed_combat_lines += 1;
        match &event {
            ParsedEvent::Damage {
                direction,
                amount,
                ..
            } => {
                match direction {
                    Direction::Incoming => {
                        self.stats.incoming_damage_events += 1;
                        if let Some(value) = amount {
                            self.stats.incoming_damage_hp += *value;
                        }
                    }
                    Direction::Outgoing => {
                        self.stats.outgoing_damage_events += 1;
                        if let Some(value) = amount {
                            self.stats.outgoing_damage_hp += *value;
                        }
                    }
                }
                if amount.is_none() {
                    self.stats.damage_without_numeric_amount += 1;
                }
            }
            ParsedEvent::EnergyEffect { perspective, .. } => {
                self.stats.energy_effect_events += 1;
                match perspective {
                    Perspective::Incoming => self.stats.incoming_energy_effects += 1,
                    Perspective::Outgoing => self.stats.outgoing_energy_effects += 1,
                    Perspective::Unknown => {
                        self.stats.energy_effects_with_unknown_direction += 1
                    }
                }
            }
            ParsedEvent::WarpAttempt { action, .. } => match action {
                WarpAction::ScrambleAttempt => self.stats.warp_scramble_attempts += 1,
                WarpAction::DisruptionAttempt => self.stats.warp_disruption_attempts += 1,
            },
        }
        self.events.push(event);
    }
}

/// Parse a complete Gamelog from any buffered reader.
pub fn parse_reader<R: BufRead>(mut reader: R, source: Option<String>) -> io::Result<ParseReport> {
    let encoding = encoding::LogEncoding::detect(reader.fill_buf()?);
    let mut report = ParseReport::new(source);
    if encoding == encoding::LogEncoding::Utf8 {
        let mut line = Vec::new();
        loop {
            line.clear();
            if reader.read_until(b'\n', &mut line)? == 0 { break; }
            record_line(&mut report, &encoding.decode(&line));
        }
    } else {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes)?;
        for line in encoding.decode(&bytes).lines() { record_line(&mut report, line); }
    }
    Ok(report)
}

fn record_line(report: &mut ParseReport, raw_line: &str) {
    report.stats.total_lines += 1;
    let plain = strip_markup(raw_line);
    if let Some((listener, value)) = locale::header(&plain) {
        if listener { report.listener = Some(value.to_owned()); }
        else { report.session_started = Some(value.to_owned()); }
        return;
    }
    let Some((timestamp, category, message)) = parse_envelope(&plain) else { return; };
    if !locale::is_combat(&category) { return; }
    report.stats.combat_lines += 1;
    if let Some(event) = parse_log_line(raw_line) {
        report.record_event(event);
    } else {
        report.stats.unparsed_combat_lines += 1;
        if report.unparsed_samples.len() < MAX_UNPARSED_SAMPLES {
            report.unparsed_samples.push(UnparsedCombatLine {
                line_number: report.stats.total_lines,
                timestamp,
                message,
            });
        }
    }
}

/// Parse a complete log held in memory.
pub fn parse_text(input: &str, source: Option<String>) -> ParseReport {
    parse_reader(input.as_bytes(), source).expect("reading from a string cannot fail")
}

/// Parse one EVE log line. Non-combat and ambiguous lines are ignored.
pub fn parse_log_line(raw_line: &str) -> Option<ParsedEvent> {
    let plain = strip_markup(raw_line);
    let (timestamp, category, message) = parse_envelope(&plain)?;
    if !locale::is_combat(&category) { return None; }
    let color = extract_first_color(raw_line);
    parse_warp_attempt(&timestamp, &message)
        .or_else(|| parse_energy_effect(&timestamp, &message, color.as_deref()))
        .or_else(|| parse_markup_combat(&timestamp, raw_line, color.as_deref()))
        .or_else(|| parse_numeric_damage(&timestamp, &message))
        .or_else(|| parse_text_damage(&timestamp, &message, color.as_deref()))
}

/// Remove EVE rich-text tags while keeping their textual content.
pub fn strip_markup(input: &str) -> String {
    static TAG_RE: OnceLock<Regex> = OnceLock::new();
    static SPACE_RE: OnceLock<Regex> = OnceLock::new();
    let tags = TAG_RE.get_or_init(|| Regex::new(r"(?is)<[^>]*>").expect("valid tag regex"));
    let spaces = SPACE_RE.get_or_init(|| {
        Regex::new(r"[\s\x{00a0}\x{2007}\x{202f}]+").expect("valid whitespace regex")
    });

    let decoded = tags
        .replace_all(input, " ")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&ndash;", "–")
        .replace("&mdash;", "—");
    let normalized = spaces.replace_all(&decoded, " ")
        .replace(" – ", " - ").replace(" — ", " - ").replace(" − ", " - ").replace(" － ", " - ");
    let normalized = normalized.trim_start_matches('\u{feff}').trim();
    for dash in ["– ", "— ", "− ", "－ "] {
        if let Some(tail) = normalized.strip_prefix(dash) { return format!("- {tail}"); }
    }
    normalized.to_owned()
}

fn parse_envelope(line: &str) -> Option<(String, String, String)> {
    static LINE_RE: OnceLock<Regex> = OnceLock::new();
    let regex = LINE_RE.get_or_init(|| {
        Regex::new(
            r"^\[\s*(\d{4}[.\-/]\d{1,2}[.\-/]\d{1,2}[ T]\d{1,2}:\d{2}:\d{2}(?:[.,]\d+)?)\s*\]\s*[（(]([^）)]+)[）)]\s*(.*)$",
        )
        .expect("valid EVE line regex")
    });
    let captures = regex.captures(line)?;
    Some((
        captures.get(1)?.as_str().to_owned(),
        captures.get(2)?.as_str().trim().to_owned(),
        captures.get(3)?.as_str().trim().to_owned(),
    ))
}

fn color_regex() -> &'static Regex {
    static COLOR_RE: OnceLock<Regex> = OnceLock::new();
    COLOR_RE.get_or_init(|| Regex::new(r#"(?i)<(?:color\s*=|font\b[^>]*?\bcolor\s*=)\s*["']?((?:0x|#)[0-9a-f]{6,8})["']?[^>]*>"#)
        .expect("valid EVE color regex"))
}

fn normalize_color(value: &str) -> String {
    let hex = value.trim_start_matches("0x").trim_start_matches("0X").trim_start_matches('#').to_ascii_lowercase();
    if hex.len() == 6 { format!("0xff{hex}") } else { format!("0x{hex}") }
}

fn extract_first_color(raw_line: &str) -> Option<String> {
    color_regex().captures(raw_line).and_then(|c| c.get(1)).map(|m| normalize_color(m.as_str()))
}

/// Settings may suppress bold text while preserving the original color spans.
/// Select only semantic colors observed in the actual Gamelog, not arbitrary
/// color-coded strings from other message categories.
fn color_fields(raw: &str) -> Vec<(usize, usize, String)> {
    let tags: Vec<_> = color_regex().captures_iter(raw).filter_map(|c| {
        let whole = c.get(0)?;
        Some((whole.start(), whole.end(), normalize_color(c.get(1)?.as_str())))
    }).collect();
    let mut fields = Vec::new();
    for (index, (_, start, color)) in tags.iter().enumerate() {
        let end = tags.get(index + 1).map(|t| t.0).unwrap_or(raw.len());
        let value = strip_markup(&raw[*start..end]);
        if value.is_empty() || value.contains(" - ") { continue; }
        if locale::damage_color(Some(color.as_str())).is_some()
            || locale::energy_color(Some(color.as_str())) != Perspective::Unknown
            || matches!(color.as_str(), "0xffffffff" | "0xffff5900" | "0xffffb300") {
            fields.push((*start, end, value));
        }
    }
    fields
}

fn parse_warp_attempt(timestamp: &str, message: &str) -> Option<ParsedEvent> {
    let lower = message.to_ascii_lowercase();
    let (phrase, action) = if lower.starts_with("warp scramble attempt") {
        ("warp scramble attempt", WarpAction::ScrambleAttempt)
    } else if lower.starts_with("warp disruption attempt") {
        ("warp disruption attempt", WarpAction::DisruptionAttempt)
    } else {
        let (action, source, target) = locale::warp_parties(message)?;
        let source = normalize_actor(source);
        let target = normalize_actor(target);
        if source.is_empty() || target.is_empty() { return None; }
        return Some(ParsedEvent::WarpAttempt { timestamp: timestamp.into(), action, source, target });
    };

    let rest = message.get(phrase.len()..)?.trim();
    let (source, target) = split_case_insensitive(rest, " to ")?;
    let source = strip_prefix_case_insensitive(source.trim(), "from ")?;
    let source = normalize_actor(source);
    let target = normalize_actor(target);
    if source.is_empty() || target.is_empty() {
        return None;
    }

    Some(ParsedEvent::WarpAttempt {
        timestamp: timestamp.to_owned(),
        action,
        source,
        target,
    })
}

fn parse_energy_effect(
    timestamp: &str,
    message: &str,
    color: Option<&str>,
) -> Option<ParsedEvent> {
    let lower = message.to_ascii_lowercase();
    let (marker, action) = if lower.contains(" gj energy neutralized ") {
        (" gj energy neutralized ", EnergyAction::EnergyNeutralized)
    } else if lower.contains(" gj energy drained from ") {
        (" gj energy drained from ", EnergyAction::EnergyDrained)
    } else {
        return None;
    };

    let position = lower.find(marker)?;
    let amount_gj = parse_number(&message[..position])?;
    let rest = message[position + marker.len()..].trim();
    let (counterparty, module) = rest.rsplit_once(" - ").unwrap_or((rest, match action {
        EnergyAction::EnergyNeutralized => "Energy neutralizer (model not logged)",
        EnergyAction::EnergyDrained => "Energy nosferatu (model not logged)",
    }));
    let counterparty = normalize_actor(counterparty);
    let module = module.trim().to_owned();
    if counterparty.is_empty() || module.is_empty() {
        return None;
    }

    // In the supplied EVE log, cyan means a locally generated combat event and
    // red means a remote/incoming event. Keep unknown colors explicitly unknown.
    let perspective = locale::energy_color(color);

    Some(ParsedEvent::EnergyEffect {
        timestamp: timestamp.to_owned(),
        action,
        perspective,
        counterparty,
        module,
        amount_gj,
        color: color.map(ToOwned::to_owned),
    })
}

/// Parse structured rich-text records without relying on the language of prose.
/// Require known combat colors and explicit bold fields to establish direction.
fn parse_markup_combat(timestamp: &str, raw: &str, color: Option<&str>) -> Option<ParsedEvent> {
    if locale::damage_color(color).is_none() && locale::energy_color(color) == Perspective::Unknown { return None; }
    static BOLD: OnceLock<Regex> = OnceLock::new();
    let re = BOLD.get_or_init(|| Regex::new(r"(?is)<b(?:\s[^>]*)?>(.*?)</b\s*>").expect("bold fields"));
    let mut fields: Vec<_> = re.captures_iter(raw).filter_map(|c| {
        let whole = c.get(0)?;
        let value = strip_markup(c.get(1)?.as_str());
        if value.is_empty() { None } else { Some((whole.start(), whole.end(), value)) }
    }).collect();
    if fields.len() < 2 {
        let colored = color_fields(raw);
        if colored.len() > fields.len() { fields = colored; }
    }
    if fields.is_empty() { return None; }

    let plain = strip_markup(raw);
    let explicit = parse_envelope(&plain).and_then(|(_, _, m)| locale::localized_numeric(&m).map(|(_, d, _)| d));
    let damage_direction = locale::damage_color(color);
    if explicit.is_some() && damage_direction.is_some() && explicit != damage_direction { return None; }
    let energy_perspective = locale::energy_color(color);
    let numeric = fields.iter().enumerate().find_map(|(i, (_, _, text))| {
        if let Some(value) = parse_number(text) { return Some((i, value, false)); }
        let (value, unit) = text.rsplit_once(' ')?;
        if !matches!(unit.to_lowercase().as_str(), "gj" | "гдж" | "ギガジュール" | "吉焦" | "기가줄") { return None; }
        Some((i, parse_number(value)?, true))
    });
    // A colored simple notification can omit the amount. An explicit bold
    // actor and a recognizable hit-quality tail are still usable.
    let Some((amount_idx, amount, unit)) = numeric else {
        let direction = damage_direction?;
        if fields.len() != 1 { return None; }
        let (_, end, actor) = &fields[0];
        let tail = strip_markup(raw.get(*end..)?);
        if !tail.starts_with("- ") { return None; }
        let rest = format!("{actor} {tail}");
        let (counterparty, weapon, quality, weapon_source) = split_actor_weapon_quality(&rest, direction)?;
        if quality.is_none() { return None; }
        return Some(ParsedEvent::Damage { timestamp: timestamp.into(), direction,
            counterparty, weapon, weapon_source, amount: None, quality });
    };
    if (unit && energy_perspective == Perspective::Unknown) || (!unit && damage_direction.is_none()) {
        return None;
    }

    // Only combine multiple bold parts when the raw text explicitly contains
    // the slash-delimited ship/pilot syntax (including nested colored spans).
    let actors: Vec<_> = fields.iter().enumerate().filter(|(i, _)| *i != amount_idx).map(|(_, f)| f).collect();
    let actor_start = actors.first()?.0;
    let actor_end = actors.last()?.1;
    let actor_text = if actors.len() == 1 { actors[0].2.clone() } else {
        let combined = raw.get(actor_start..actor_end)?;
        if !combined.contains('/') || (fields[amount_idx].0 > actor_start && fields[amount_idx].1 < actor_end) { return None; }
        strip_markup(combined)
    };
    let (actor, drone) = if damage_direction == Some(Direction::Outgoing) {
        (normalize_actor(&actor_text), None)
    } else {
        normalize_incoming_actor(&actor_text)
    };
    if actor.is_empty() || locale::is_self_actor(&actor) { return None; }
    let end = actor_end.max(fields[amount_idx].1);
    let suffix = strip_markup(raw.get(end..)?);
    let parts: Vec<_> = suffix.split(" - ").map(str::trim).collect();
    let tail: Vec<&str> = if let Some(first) = suffix.strip_prefix("- ") {
        first.split(" - ").map(str::trim).filter(|s| !s.is_empty()).collect()
    } else if parts.len() > 1 {
        parts[1..].iter().copied().filter(|s| !s.is_empty()).collect()
    } else { Vec::new() };

    if unit {
        let raw_module = tail.first().copied();
        let action = locale::energy_action(&plain)
            .or_else(|| raw_module.and_then(|m| locale::energy_action(canonical_type_name(m).unwrap_or(m))))?;
        let module = raw_module.map(str::to_owned).unwrap_or_else(|| match action {
            EnergyAction::EnergyNeutralized => "Energy neutralizer (model not logged)".into(),
            EnergyAction::EnergyDrained => "Energy nosferatu (model not logged)".into(),
        });
        return Some(ParsedEvent::EnergyEffect {
            timestamp: timestamp.into(), action, perspective: energy_perspective,
            counterparty: actor, module, amount_gj: amount, color: color.map(str::to_owned),
        });
    }

    let direction = damage_direction?;
    let (weapon, quality) = match tail.as_slice() {
        [first, .., last] => (Some((*first).to_owned()), Some((*last).to_owned())),
        [only] if is_hit_quality(only) => (None, Some((*only).to_owned())),
        [only] if looks_like_weapon(only) => (Some((*only).to_owned()), None),
        _ => (None, None),
    };
    let (weapon, weapon_source) = if let Some(weapon) = weapon {
        (Some(weapon), Some(WeaponSource::ExplicitInLog))
    } else if direction == Direction::Incoming && drone.is_some() {
        (drone, Some(WeaponSource::InferredFromDroneName))
    } else { (None, None) };
    Some(ParsedEvent::Damage { timestamp: timestamp.into(), direction, counterparty: actor,
        weapon, weapon_source, amount: Some(amount), quality })
}

fn parse_numeric_damage(timestamp: &str, message: &str) -> Option<ParsedEvent> {
    let (amount, direction, rest) = locale::localized_numeric(message)?;
    let (actor, weapon, quality, weapon_source) =
        if let Some((before_last, last)) = rest.rsplit_once(" - ") {
            if !is_hit_quality(last) && !looks_like_weapon(last) {
                if let Some((actor, weapon)) = before_last.rsplit_once(" - ") {
                    let actor = if direction == Direction::Incoming { normalize_incoming_actor(actor).0 } else { normalize_actor(actor) };
                    (actor, Some(weapon.trim().to_owned()), Some(last.trim().to_owned()), Some(WeaponSource::ExplicitInLog))
                } else {
                    // A single unknown suffix could be weapon or hit quality.
                    // Retain the actor without inventing a weapon or merging the
                    // unknown suffix into the pilot key.
                    split_actor_weapon_quality(before_last, direction)?
                }
            } else { split_actor_weapon_quality(rest, direction)? }
        } else { split_actor_weapon_quality(rest, direction)? };
    if actor.is_empty() {
        return None;
    }

    Some(ParsedEvent::Damage {
        timestamp: timestamp.to_owned(),
        direction,
        counterparty: actor,
        weapon,
        weapon_source,
        amount: Some(amount),
        quality,
    })
}

fn parse_text_damage(timestamp: &str, message: &str, color: Option<&str>) -> Option<ParsedEvent> {
    let lower = message.to_ascii_lowercase();

    // Incoming misses can expose a weapon even when no damage number is logged.
    if let Some((raw_actor, suffix)) = locale::incoming_miss(message) {
        let suffix = suffix.trim();
        let explicit_weapon = suffix
            .strip_prefix('-')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned);
        let (actor, drone_weapon) = normalize_incoming_actor(raw_actor);
        let (weapon, weapon_source) = if let Some(value) = explicit_weapon {
            (Some(value), Some(WeaponSource::ExplicitInLog))
        } else if let Some(value) = drone_weapon {
            (Some(value), Some(WeaponSource::InferredFromDroneName))
        } else {
            (None, None)
        };
        return Some(ParsedEvent::Damage {
            timestamp: timestamp.to_owned(),
            direction: Direction::Incoming,
            counterparty: actor,
            weapon,
            weapon_source,
            amount: None,
            quality: Some("Misses".to_owned()),
        });
    }

    // Local weapon/drone misses: "Your [group of] weapon misses target completely".
    if lower.starts_with("your ") {
        if let Some(position) = lower.find(" misses ") {
            let weapon_prefix = message.get("Your ".len()..position)?.trim();
            let rest = message.get(position + " misses ".len()..)?.trim();
            if let Some(completely) = rest.to_ascii_lowercase().find(" completely") {
                let target = rest[..completely].trim();
                let suffix = rest[completely + " completely".len()..].trim();
                let explicit_weapon = suffix
                    .strip_prefix('-')
                    .map(str::trim)
                    .filter(|value| !value.is_empty());
                let inferred_weapon = strip_prefix_case_insensitive(weapon_prefix, "group of ")
                    .unwrap_or(weapon_prefix)
                    .trim();
                let weapon = explicit_weapon.unwrap_or(inferred_weapon).to_owned();
                if !target.is_empty() && !weapon.is_empty() {
                    return Some(ParsedEvent::Damage {
                        timestamp: timestamp.to_owned(),
                        direction: Direction::Outgoing,
                        counterparty: normalize_actor(target),
                        weapon: Some(weapon),
                        // The local weapon is named in the "Your ... misses" prefix
                        // even when the optional suffix is absent.
                        weapon_source: Some(WeaponSource::ExplicitInLog),
                        amount: None,
                        quality: Some("Misses".to_owned()),
                    });
                }
            }
        }
    }

    // Simple Damage Notifications may omit the numeric amount. The hit quality
    // at the end of the line is the discriminator that keeps ordinary text out.
    if message.split_whitespace().next().and_then(parse_number).is_some() { return None; }
    let direction = locale::damage_color(color).unwrap_or(Direction::Incoming);
    let (actor, weapon, quality, weapon_source) =
        split_actor_weapon_quality(message, direction)?;
    if actor.is_empty() || quality.is_none() || locale::is_self_actor(&actor)
        || ["your ", "dein ", "deine ", "ваш ", "ваша ", "votre ", "vos ", "tu ", "tus "]
            .iter().any(|prefix| actor.to_lowercase().starts_with(*prefix)) {
        return None;
    }

    Some(ParsedEvent::Damage {
        timestamp: timestamp.to_owned(),
        direction,
        counterparty: actor,
        weapon,
        weapon_source,
        amount: None,
        quality,
    })
}

fn split_actor_weapon_quality(
    rest: &str,
    direction: Direction,
) -> Option<(String, Option<String>, Option<String>, Option<WeaponSource>)> {
    let (before_quality, quality) = match rest.rsplit_once(" - ") {
        Some((left, right)) if is_hit_quality(right) => {
            (left.trim(), Some(right.trim().to_owned()))
        }
        _ => (rest.trim(), None),
    };

    let (actor, weapon) = if quality.is_some() {
        match before_quality.rsplit_once(" - ") {
            Some((left, right)) if !left.trim().is_empty() && !right.trim().is_empty() => {
                (left.trim(), Some(right.trim().to_owned()))
            }
            _ => (before_quality, None),
        }
    } else {
        match before_quality.rsplit_once(" - ") {
            Some((left, right)) if looks_like_weapon(right) => {
                (left.trim(), Some(right.trim().to_owned()))
            }
            _ => (before_quality, None),
        }
    };

    let (counterparty, drone_weapon) = match direction {
        Direction::Incoming => normalize_incoming_actor(actor),
        Direction::Outgoing => (normalize_actor(actor), None),
    };
    if counterparty.is_empty() {
        return None;
    }

    let (weapon, weapon_source) = if let Some(explicit) = weapon {
        (Some(explicit), Some(WeaponSource::ExplicitInLog))
    } else if let Some(drone) = drone_weapon {
        (Some(drone), Some(WeaponSource::InferredFromDroneName))
    } else {
        (None, None)
    };

    Some((counterparty, weapon, quality, weapon_source))
}

/// Convert "Drone II belonging to Pilot" to (Pilot, Some(Drone II)).
fn normalize_incoming_actor(value: &str) -> (String, Option<String>) {
    if let Some((drone, owner)) = locale::drone_owner(value) {
        if !owner.is_empty() { return (normalize_actor(owner), Some(drone.to_owned())); }
    }
    static BELONGING_RE: OnceLock<Regex> = OnceLock::new();
    let regex = BELONGING_RE.get_or_init(|| {
        Regex::new(r"(?i)^(.+?)\s+belonging to\s+(.+)$")
            .expect("valid drone owner regex")
    });
    if let Some(captures) = regex.captures(value.trim()) {
        let drone = captures.get(1).map(|m| m.as_str().trim().to_owned());
        let owner = captures.get(2).map(|m| normalize_actor(m.as_str()));
        if let (Some(drone), Some(owner)) = (drone, owner) {
            if !drone.is_empty() && !owner.is_empty() {
                return (owner, Some(drone));
            }
        }
    }
    (normalize_actor(value), None)
}

fn parse_number(value: &str) -> Option<f64> {
    let compact: String = value
        .trim()
        .trim_start_matches('+')
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '\u{00a0}' && *ch != '\u{202f}')
        .collect();
    if compact.is_empty() {
        return None;
    }

    let normalized = if compact.contains(',') && compact.contains('.') {
        let last_comma = compact.rfind(',')?;
        let last_dot = compact.rfind('.')?;
        if last_comma > last_dot {
            compact.replace('.', "").replace(',', ".")
        } else {
            compact.replace(',', "")
        }
    } else if compact.contains(',') {
        let digits_after = compact.len().saturating_sub(compact.rfind(',')? + 1);
        if digits_after == 1 || digits_after == 2 {
            compact.replace(',', ".")
        } else {
            compact.replace(',', "")
        }
    } else if compact.contains('.') {
        let digits_after = compact.len().saturating_sub(compact.rfind('.')? + 1);
        if digits_after == 3 {
            compact.replace('.', "")
        } else {
            compact
        }
    } else {
        compact
    };
    normalized.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)
}

fn is_hit_quality(value: &str) -> bool {
    locale::hit_quality(value)
}

fn looks_like_weapon(value: &str) -> bool {
    if canonical_type_name(value).is_some() || locale::localized_weapon_family(value).is_some() { return true; }
    let value = value.to_ascii_lowercase();
    [
        "missile", "launcher", "blaster", "railgun", "autocannon", "artillery",
        "cannon", "neutron", "ion ", "electron", "pulse laser", "beam laser", "laser",
        "torpedo", "rocket", "smartbomb", "disintegrator", "entropic", "bomb launcher",
        "infiltrator", "hobgoblin", "warrior", "vespa", "hornet", "hammerhead", "ogre",
        "berserker", "wasp", "garde", "curator", "bouncer", "sentry", "praetor",
        "acolyte", "valkyrie", "warden", "templar", "dragonfly", "firbolg", "einherji",
    ]
    .iter()
    .any(|needle| value.contains(needle))
}

fn normalize_actor(value: &str) -> String {
    static SPACE_RE: OnceLock<Regex> = OnceLock::new();
    static DOUBLE_SLASH_RE: OnceLock<Regex> = OnceLock::new();
    static SLASH_SPACE_RE: OnceLock<Regex> = OnceLock::new();
    let spaces = SPACE_RE.get_or_init(|| Regex::new(r"\s+").expect("valid whitespace regex"));
    let double_slash = DOUBLE_SLASH_RE
        .get_or_init(|| Regex::new(r"\s*/\s*/\s*").expect("valid slash regex"));
    let slash_space = SLASH_SPACE_RE
        .get_or_init(|| Regex::new(r"\s*/\s*").expect("valid slash spacing regex"));

    let normalized = spaces.replace_all(value.trim(), " ");
    let normalized = double_slash.replace_all(&normalized, " / ");
    let normalized = slash_space.replace_all(&normalized, " / ");
    normalized.trim().trim_matches('/').trim().to_owned()
}

fn split_case_insensitive<'a>(value: &'a str, needle: &str) -> Option<(&'a str, &'a str)> {
    let lower = value.to_ascii_lowercase();
    let position = lower.find(&needle.to_ascii_lowercase())?;
    Some((&value[..position], &value[position + needle.len()..]))
}

fn strip_prefix_case_insensitive<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    if !value.get(..prefix.len())?.eq_ignore_ascii_case(prefix) { return None; }
    value.get(prefix.len()..)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> ParsedEvent {
        parse_log_line(line).expect("line should be parsed")
    }

    #[test]
    fn parses_incoming_numeric_damage_with_weapon() {
        match parse("[ 2026.12.14 17:15:02 ] (combat) <color=0xffcc0000><b>14</b> <font>from</font> <b>Arch Gistii Thug</b> - Nova Light Missile - Hits") {
            ParsedEvent::Damage { direction, counterparty, weapon, amount, quality, .. } => {
                assert_eq!(direction, Direction::Incoming);
                assert_eq!(counterparty, "Arch Gistii Thug");
                assert_eq!(weapon.as_deref(), Some("Nova Light Missile"));
                assert_eq!(amount, Some(14.0));
                assert_eq!(quality.as_deref(), Some("Hits"));
            }
            _ => panic!("expected damage"),
        }
    }

    #[test]
    fn parses_damage_without_weapon_name() {
        match parse("[ 2026.12.14 17:14:59 ] (combat) <b>4</b> from <b>Arch Gistii Thug</b> - Grazes") {
            ParsedEvent::Damage { weapon, amount, quality, .. } => {
                assert_eq!(weapon, None);
                assert_eq!(amount, Some(4.0));
                assert_eq!(quality.as_deref(), Some("Grazes"));
            }
            _ => panic!("expected damage"),
        }
    }

    #[test]
    fn parses_outgoing_drone_damage() {
        match parse("[ 2026.12.14 17:15:23 ] (combat) <b>136</b> to Example Delta[TSTB](Vargur) - Infiltrator II - Smashes") {
            ParsedEvent::Damage { direction, counterparty, weapon, amount, .. } => {
                assert_eq!(direction, Direction::Outgoing);
                assert_eq!(counterparty, "Example Delta[TSTB](Vargur)");
                assert_eq!(weapon.as_deref(), Some("Infiltrator II"));
                assert_eq!(amount, Some(136.0));
            }
            _ => panic!("expected damage"),
        }
    }

    #[test]
    fn parses_incoming_miss_and_weapon() {
        match parse("[ 2026.12.14 17:30:35 ] (combat) ExampleAlpha misses you completely - Mega Pulse Laser II") {
            ParsedEvent::Damage { direction, counterparty, weapon, amount, quality, .. } => {
                assert_eq!(direction, Direction::Incoming);
                assert_eq!(counterparty, "ExampleAlpha");
                assert_eq!(weapon.as_deref(), Some("Mega Pulse Laser II"));
                assert_eq!(amount, None);
                assert_eq!(quality.as_deref(), Some("Misses"));
            }
            _ => panic!("expected damage"),
        }
    }

    #[test]
    fn attributes_drone_miss_to_owner() {
        match parse("[ 2026.12.14 19:46:14 ] (combat) Berserker II belonging to Example Beta Pilot misses you completely - Berserker II") {
            ParsedEvent::Damage { counterparty, weapon, .. } => {
                assert_eq!(counterparty, "Example Beta Pilot");
                assert_eq!(weapon.as_deref(), Some("Berserker II"));
            }
            _ => panic!("expected damage"),
        }
    }

    #[test]
    fn parses_outgoing_group_miss() {
        match parse("[ 2026.12.14 18:14:38 ] (combat) Your group of Heavy Neutron Blaster II misses ExampleGamma completely - Heavy Neutron Blaster II") {
            ParsedEvent::Damage { direction, counterparty, weapon, .. } => {
                assert_eq!(direction, Direction::Outgoing);
                assert_eq!(counterparty, "ExampleGamma");
                assert_eq!(weapon.as_deref(), Some("Heavy Neutron Blaster II"));
            }
            _ => panic!("expected damage"),
        }
    }

    #[test]
    fn parses_simple_damage_notification_without_number() {
        match parse("[ 2026.12.14 17:13:12 ] (combat) Hospodar Liminal Damavik - Majorana Light Missile - Hits") {
            ParsedEvent::Damage { direction, counterparty, weapon, amount, .. } => {
                assert_eq!(direction, Direction::Incoming);
                assert_eq!(counterparty, "Hospodar Liminal Damavik");
                assert_eq!(weapon.as_deref(), Some("Majorana Light Missile"));
                assert_eq!(amount, None);
            }
            _ => panic!("expected damage"),
        }
    }

    #[test]
    fn color_distinguishes_local_and_remote_neutralization() {
        let local = parse("[ 2026.12.14 17:14:58 ] (combat) <color=0xff7fffff><b>360 GJ</b> energy neutralized Vargur / Example Delta TSTC / - Medium Energy Neutralizer II");
        let remote = parse("[ 2026.12.14 17:30:07 ] (combat) <color=0xffe57f7f><b>419 GJ</b> energy neutralized Nightmare / ExampleAlpha TSTA / - Heavy Abyssal Energy Neutralizer");
        match local {
            ParsedEvent::EnergyEffect { perspective, counterparty, module, amount_gj, .. } => {
                assert_eq!(perspective, Perspective::Outgoing);
                assert!(counterparty.contains("Example Delta"));
                assert_eq!(module, "Medium Energy Neutralizer II");
                assert_eq!(amount_gj, 360.0);
            }
            _ => panic!("expected energy effect"),
        }
        match remote {
            ParsedEvent::EnergyEffect { perspective, counterparty, module, amount_gj, .. } => {
                assert_eq!(perspective, Perspective::Incoming);
                assert!(counterparty.contains("ExampleAlpha"));
                assert_eq!(module, "Heavy Abyssal Energy Neutralizer");
                assert_eq!(amount_gj, 419.0);
            }
            _ => panic!("expected energy effect"),
        }
    }

    #[test]
    fn parses_nosferatu_drain_as_locally_colored_event() {
        match parse("[ 2026.12.14 18:12:33 ] (combat) <color=0xff7fffff><b>+8 GJ</b> energy drained from Ishtar / ExampleEpsilon TSTD / - Small Energy Nosferatu II") {
            ParsedEvent::EnergyEffect { action, perspective, counterparty, amount_gj, .. } => {
                assert_eq!(action, EnergyAction::EnergyDrained);
                assert_eq!(perspective, Perspective::Outgoing);
                assert!(counterparty.contains("ExampleEpsilon"));
                assert_eq!(amount_gj, 8.0);
            }
            _ => panic!("expected energy effect"),
        }
    }

    #[test]
    fn parses_warp_attempts_and_keeps_source_target() {
        match parse("[ 2026.12.14 17:15:49 ] (combat) <b>Warp disruption attempt</b> <font>from</font> <b>Nightmare</b> / ExampleAlpha TSTA / to Vargur / Example Delta TSTC /") {
            ParsedEvent::WarpAttempt { action, source, target, .. } => {
                assert_eq!(action, WarpAction::DisruptionAttempt);
                assert!(source.contains("ExampleAlpha"));
                assert!(target.contains("Example Delta"));
            }
            _ => panic!("expected warp event"),
        }
    }

    #[test]
    fn unknown_energy_color_is_not_guessed() {
        match parse("[ 2026.12.14 17:30:07 ] (combat) <color=0xff123456><b>10 GJ</b> energy neutralized Ship / Pilot / - Energy Neutralizer II") {
            ParsedEvent::EnergyEffect { perspective, .. } => {
                assert_eq!(perspective, Perspective::Unknown);
            }
            _ => panic!("expected energy effect"),
        }
    }

    #[test]
    fn parses_anonymized_sample_fixture_without_unrecognized_combat_lines() {
        let input = include_str!("../tests/fixtures/current-format.log");
        let report = parse_text(input, None);
        assert_eq!(report.stats.combat_lines, 12);
        assert_eq!(report.stats.parsed_combat_lines, 12);
        assert_eq!(report.stats.unparsed_combat_lines, 0);
        assert_eq!(report.listener.as_deref(), Some("Sample Pilot"));
    }

    #[test]
    fn strips_html_and_decodes_entities() {
        assert_eq!(strip_markup("<b>A &amp; B</b>"), "A & B");
    }
}
