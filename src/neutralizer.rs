//! Estimate the number of identical neutralizers from the spacing of actual
//! incoming activation notifications, not the filesystem polling time.

use std::collections::VecDeque;
use eve_log_parser::{canonical_type_name, locale};

/// These conservative observation windows are deliberately shorter than the
/// usual 6/12/24-second small/medium/heavy cycles. They are estimates: heat,
/// bonuses and abyssal attributes can change the real cycle time.
pub fn observation_window_ms(module: &str) -> Option<i64> {
    let canonical = canonical_type_name(module).unwrap_or(module);
    let lower = canonical.to_lowercase();
    let is_neutralizer = lower.contains("neutralizer") || lower.contains("neutraliser")
        || locale::localized_module_family(module) == Some("Energy neutralizer");
    if !is_neutralizer { return None; }
    let has = |words: &[&str]| words.iter().any(|word| lower.contains(*word));
    // Capital or missing-size models are intentionally not estimated.
    if has(&["capital", "капитал", "超大型"]) { return None; }
    if has(&["heavy", "тяжел", "тяжёл", "schwer", "lourd", "pesad", "大型", "ヘビー", "重型", "대형"]) {
        Some(20_000)
    } else if has(&["medium", "средн", "mittel", "moyen", "mediano", "medio", "中型", "ミディアム", "중형"]) {
        Some(10_000)
    } else if has(&["small", "малый", "малая", "малого", "малой", "klein", "petit", "pequeñ", "小型", "スモール", "소형"]) {
        Some(5_000)
    } else {
        None
    }
}

#[derive(Clone, Debug)]
pub struct NeutralizerCounter {
    window_ms: i64,
    recent: VecDeque<i64>,
    peak: usize,
}

impl NeutralizerCounter {
    pub fn new(window_ms: i64) -> Self {
        Self { window_ms, recent: VecDeque::new(), peak: 0 }
    }

    /// Each actual incoming log line counts as one activation. Equal timestamps
    /// must not be deduplicated: several identical modules can fire in one tick.
    pub fn observe(&mut self, timestamp_ms: i64) {
        let newest = self.recent.back().copied().unwrap_or(timestamp_ms).max(timestamp_ms);
        let cutoff = newest - self.window_ms;
        if timestamp_ms < cutoff {
            // An old, out-of-order record outside the window cannot establish
            // concurrency with the current activations.
            return;
        }
        while self.recent.front().is_some_and(|time| *time < cutoff) {
            self.recent.pop_front();
        }
        // Insert chronologically even if a slightly late record arrives.
        let index = self.recent.iter().position(|time| *time > timestamp_ms).unwrap_or(self.recent.len());
        self.recent.insert(index, timestamp_ms);
        self.peak = self.peak.max(self.recent.len());
    }

    /// Keep the maximum observed estimate throughout this attacker encounter
    /// rather than dropping the count between successive module cycles.
    pub fn estimated_count(&self) -> Option<usize> {
        (self.peak > 0).then_some(self.peak)
    }

    pub fn window_seconds(&self) -> i64 { self.window_ms / 1000 }
}

/// Convert EVE's date/time envelope into a monotonic calendar millisecond value.
/// The absolute epoch is irrelevant; this handles midnight, leap days, all date
/// separators accepted by the parser, and optional fractional seconds.
pub fn timestamp_millis(timestamp: &str) -> Option<i64> {
    let (date, time) = timestamp.trim().split_once(|c: char| c == ' ' || c == 'T')?;
    let mut date = date.split(|c: char| matches!(c, '.' | '-' | '/'));
    let year: i64 = date.next()?.parse().ok()?;
    let month: usize = date.next()?.parse().ok()?;
    let day: i64 = date.next()?.parse().ok()?;
    if date.next().is_some() || !(1..=9999).contains(&year) || !(1..=12).contains(&month) {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let lengths: [i64; 12] = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if day < 1 || day > lengths[month - 1] { return None; }
    let previous_year = year - 1;
    let days = 365 * previous_year + previous_year / 4 - previous_year / 100 + previous_year / 400
        + lengths[..month - 1].iter().sum::<i64>() + day - 1;
    let mut time = time.split(':');
    let hour: i64 = time.next()?.parse().ok()?;
    let minute: i64 = time.next()?.parse().ok()?;
    let seconds = time.next()?;
    if time.next().is_some() || !(0..24).contains(&hour) || !(0..60).contains(&minute) { return None; }
    let (whole, fraction) = seconds.split_once(|c: char| c == '.' || c == ',').unwrap_or((seconds, ""));
    let seconds: i64 = whole.parse().ok()?;
    if !(0..60).contains(&seconds) || !fraction.bytes().all(|byte| byte.is_ascii_digit()) { return None; }
    let mut millis = 0i64;
    for i in 0..3 {
        millis = millis * 10 + fraction.as_bytes().get(i).map_or(0, |byte| i64::from(*byte - b'0'));
    }
    Some(((days * 24 + hour) * 3600 + minute * 60 + seconds) * 1000 + millis)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heavy_abyssal_repeats_are_not_total_activation_count() {
        let mut tracker = NeutralizerCounter::new(20_000);
        for (seconds, expected) in [(0, 1), (12, 2), (24, 2), (36, 2), (48, 2), (60, 2)] {
            tracker.observe(seconds * 1000);
            assert_eq!(tracker.estimated_count(), Some(expected));
        }
        let mut single = NeutralizerCounter::new(20_000);
        for seconds in [0, 24, 48, 72] { single.observe(seconds * 1000); }
        assert_eq!(single.estimated_count(), Some(1));
    }

    #[test]
    fn simultaneous_activations_and_inclusive_window() {
        let mut tracker = NeutralizerCounter::new(20_000);
        for time in [0, 0, 20_000] { tracker.observe(time); }
        assert_eq!(tracker.estimated_count(), Some(3));
        tracker.observe(24_000);
        assert_eq!(tracker.estimated_count(), Some(3));
        assert_eq!(tracker.recent.len(), 2);
    }

    #[test]
    fn conservative_size_windows_and_no_guess_for_unrecognized_models() {
        assert_eq!(observation_window_ms("Heavy Abyssal Energy Neutralizer"), Some(20_000));
        assert_eq!(observation_window_ms("Medium Energy Neutralizer II"), Some(10_000));
        assert_eq!(observation_window_ms("Small Energy Neutralizer II"), Some(5_000));
        assert_eq!(observation_window_ms("Тяжелый нейтрализатор энергии"), Some(20_000));
        assert_eq!(observation_window_ms("Heavy Energy Nosferatu II"), None);
        assert_eq!(observation_window_ms("Energy neutralizer (model not logged)"), None);
        assert_eq!(observation_window_ms("Capital Energy Neutralizer I"), None);
    }

    #[test]
    fn all_size_windows_include_the_boundary_but_not_the_next_millisecond() {
        for (module, window_ms) in [
            ("Small Energy Neutralizer II", 5_000),
            ("Medium Energy Neutralizer II", 10_000),
            ("Heavy Abyssal Energy Neutralizer", 20_000),
        ] {
            assert_eq!(observation_window_ms(module), Some(window_ms));
            let mut inside = NeutralizerCounter::new(window_ms);
            inside.observe(0);
            inside.observe(window_ms);
            assert_eq!(inside.estimated_count(), Some(2));
            let mut outside = NeutralizerCounter::new(window_ms);
            outside.observe(0);
            outside.observe(window_ms + 1);
            assert_eq!(outside.estimated_count(), Some(1));
        }
    }

    #[test]
    fn timestamps_across_midnight_and_fractional_formats() {
        let a = timestamp_millis("2026.12.16 23:59:55").unwrap();
        let b = timestamp_millis("2026.12.17 00:00:10").unwrap();
        assert_eq!(b - a, 15_000);
        assert_eq!(timestamp_millis("2026-12-17T0:00:10.25"), Some(b + 250));
        assert_eq!(timestamp_millis("2026/12/17 00:00:10,025"), Some(b + 25));
        assert!(timestamp_millis("2026.02.29 00:00:00").is_none());
        assert!(timestamp_millis("2024.02.29 00:00:00").is_some());
        assert!(timestamp_millis("not a timestamp").is_none());
    }
}
