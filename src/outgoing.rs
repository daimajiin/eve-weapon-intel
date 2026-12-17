//! Bounded, independent recent-shot and outgoing neutralizer indicators.

use crate::neutralizer::timestamp_millis;
use eve_log_parser::{
    is_turret_name, locale::{normalized_hit_quality, HitQuality}, Direction,
    EnergyAction, ParseReport, ParsedEvent, Perspective,
};
use std::collections::VecDeque;

pub const SHOT_SLOTS: usize = 7;
pub const NEUT_SLOTS: usize = 5;
pub const SHOT_IDLE_MS: i64 = 20_000;
pub const NEUT_IDLE_MS: i64 = 30_000;

#[derive(Debug)]
struct Recent<T> {
    values: VecDeque<T>,
    last_ms: Option<i64>,
}

impl<T> Default for Recent<T> {
    fn default() -> Self {
        Self { values: VecDeque::new(), last_ms: None }
    }
}

impl<T> Recent<T> {
    fn expire(&mut self, now_ms: i64, idle_ms: i64) {
        if self.last_ms.is_some_and(|last| now_ms.saturating_sub(last) >= idle_ms) {
            self.values.clear();
            self.last_ms = None;
        }
    }

    fn record(&mut self, value: T, stamp: i64, now: i64, idle: i64, limit: usize) {
        // Respect the actual log time, including delayed new-session discovery.
        // Never allow stale/out-of-order notifications to revive an old row.
        if stamp > now.saturating_add(5_000) || now.saturating_sub(stamp) >= idle
            || self.last_ms.is_some_and(|last| stamp < last)
        {
            return;
        }
        self.expire(stamp, idle);
        self.values.push_back(value);
        while self.values.len() > limit { self.values.pop_front(); }
        self.last_ms = Some(stamp);
    }

    fn slots<const N: usize>(&self, newest_left: bool) -> [Option<T>; N]
    where T: Copy {
        let start = N.saturating_sub(self.values.len());
        let mut slots: [Option<T>; N] = std::array::from_fn(|i| i.checked_sub(start).and_then(|j| self.values.get(j).copied()));
        // Only the presentation order changes. Chronological storage and
        // inactivity timers are unaffected, including when a row is partial.
        if newest_left { slots.reverse(); }
        slots
    }
}

#[derive(Default)]
pub struct OutgoingMonitor {
    shots: Recent<HitQuality>,
    neuts: Recent<f64>,
}

impl OutgoingMonitor {
    pub fn clear(&mut self) { *self = Self::default(); }

    pub fn expire(&mut self, now_ms: i64) {
        self.shots.expire(now_ms, SHOT_IDLE_MS);
        self.neuts.expire(now_ms, NEUT_IDLE_MS);
    }

    pub fn apply(&mut self, report: &ParseReport, now_ms: i64) {
        // The parser preserves log line order, including multiple activations
        // within one second. One logged group hit counts as one notification.
        for event in &report.events {
            match event {
                ParsedEvent::Damage {
                    timestamp, direction: Direction::Outgoing, weapon: Some(weapon),
                    quality: Some(quality), ..
                } if is_turret_name(weapon) => {
                    if let (Some(stamp), Some(quality)) =
                        (timestamp_millis(timestamp), normalized_hit_quality(quality))
                    {
                        self.shots.record(quality, stamp, now_ms, SHOT_IDLE_MS, SHOT_SLOTS);
                    }
                }
                ParsedEvent::EnergyEffect {
                    timestamp, action: EnergyAction::EnergyNeutralized,
                    perspective: Perspective::Outgoing, amount_gj, ..
                } if amount_gj.is_finite() && *amount_gj >= 0.0 => {
                    if let Some(stamp) = timestamp_millis(timestamp) {
                        self.neuts.record(*amount_gj, stamp, now_ms, NEUT_IDLE_MS, NEUT_SLOTS);
                    }
                }
                _ => {}
            }
        }
        self.expire(now_ms);
    }

    pub fn shot_slots(&self, newest_left: bool) -> [Option<HitQuality>; SHOT_SLOTS] { self.shots.slots(newest_left) }
    pub fn neut_slots(&self, newest_left: bool) -> [Option<f64>; NEUT_SLOTS] { self.neuts.slots(newest_left) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eve_log_parser::parse_text;
    use HitQuality::*;

    fn time(second: u32) -> i64 {
        timestamp_millis(&format!("2026.12.17 00:00:{second:02}")).unwrap()
    }

    #[test]
    fn only_own_turrets_and_neuts_enter_the_panel() {
        let log = concat!(
            "[ 2026.12.17 00:00:01 ] (combat) 100 from Enemy - Mega Pulse Laser II - Hits\n",
            "[ 2026.12.17 00:00:02 ] (combat) 100 to Enemy - Nova Light Missile - Hits\n",
            "[ 2026.12.17 00:00:03 ] (combat) 100 to Enemy - Ogre II - Smashes\n",
            "[ 2026.12.17 00:00:04 ] (combat) Your group of Heavy Neutron Blaster II misses Enemy completely\n",
            "[ 2026.12.17 00:00:05 ] (combat) 50 to Enemy - Mega Pulse Laser II - Grazes\n",
            "[ 2026.12.17 00:00:06 ] (combat) 200 to Enemy - Mega Pulse Laser II - Wrecks\n",
            "[ 2026.12.17 00:00:07 ] (combat) <color=0xff7fffff><b>360 GJ</b> energy neutralized Vargur / Enemy CORP / - Medium Energy Neutralizer II\n",
            "[ 2026.12.17 00:00:08 ] (combat) <color=0xffe57f7f><b>419 GJ</b> energy neutralized Nightmare / Enemy CORP / - Heavy Abyssal Energy Neutralizer\n",
            "[ 2026.12.17 00:00:09 ] (combat) <color=0xff7fffff><b>+8 GJ</b> energy drained from Enemy - Small Energy Nosferatu II\n",
            "[ 2026.12.17 00:00:10 ] (combat) 20 GJ energy neutralized Enemy - Energy Neutralizer II\n",
        );
        let mut monitor = OutgoingMonitor::default();
        monitor.apply(&parse_text(log, None), time(10));
        assert_eq!(monitor.shot_slots(false), [None, None, None, None, Some(Miss), Some(Grazes), Some(Wrecking)]);
        assert_eq!(monitor.neut_slots(false), [None, None, None, None, Some(360.0)]);
        assert_eq!(monitor.shot_slots(true), [Some(Wrecking), Some(Grazes), Some(Miss), None, None, None, None]);
        assert_eq!(monitor.neut_slots(true), [Some(360.0), None, None, None, None]);
        monitor.expire(time(25));
        assert_eq!(monitor.shot_slots(false)[6], Some(Wrecking));
        monitor.expire(time(26));
        assert_eq!(monitor.shot_slots(false), [None; SHOT_SLOTS]);
        assert_eq!(monitor.neut_slots(false)[4], Some(360.0));
        monitor.expire(time(37));
        assert_eq!(monitor.neut_slots(false), [None; NEUT_SLOTS]);
    }

    #[test]
    fn last_seven_and_five_preserve_log_order_and_reset_on_independent_gaps() {
        let mut monitor = OutgoingMonitor::default();
        let stamps = time(10);
        let mut log = String::new();
        for quality in ["Miss", "Grazes", "Glances off", "Hits", "Penetrates", "Smashes", "Wrecking", "Hits"] {
            log.push_str(&format!("[ 2026.12.17 00:00:10 ] (combat) 100 to Enemy - Mega Pulse Laser II - {quality}\n"));
        }
        for amount in 1..=7 {
            log.push_str(&format!("[ 2026.12.17 00:00:10 ] (combat) <color=0xff7fffff><b>{amount} GJ</b> energy neutralized Enemy - Medium Energy Neutralizer II\n"));
        }
        monitor.apply(&parse_text(&log, None), stamps);
        assert_eq!(monitor.shot_slots(false), [Some(Grazes),Some(Glances),Some(Hits),Some(Penetrates),Some(Smashes),Some(Wrecking),Some(Hits)]);
        assert_eq!(monitor.neut_slots(false), [Some(3.0),Some(4.0),Some(5.0),Some(6.0),Some(7.0)]);
        assert_eq!(monitor.shot_slots(true), [Some(Hits),Some(Wrecking),Some(Smashes),Some(Penetrates),Some(Hits),Some(Glances),Some(Grazes)]);
        assert_eq!(monitor.neut_slots(true), [Some(7.0),Some(6.0),Some(5.0),Some(4.0),Some(3.0)]);
        // Incoming damage or other events do not prolong either timeout.
        monitor.expire(time(30));
        assert_eq!(monitor.shot_slots(false), [None; SHOT_SLOTS]);
        assert_eq!(monitor.neut_slots(false)[4], Some(7.0));
        monitor.expire(time(40));
        assert_eq!(monitor.neut_slots(false), [None; NEUT_SLOTS]);
    }

    #[test]
    fn next_shot_after_silence_starts_a_new_row_even_in_one_batch() {
        let log = concat!(
            "[ 2026.12.17 00:00:01 ] (combat) 100 to Enemy - Mega Pulse Laser II - Hits\n",
            "[ 2026.12.17 00:00:25 ] (combat) 100 to Enemy - Mega Pulse Laser II - Penetrates\n",
        );
        let mut monitor = OutgoingMonitor::default();
        monitor.apply(&parse_text(log, None), time(25));
        assert_eq!(monitor.shot_slots(false), [None, None, None, None, None, None, Some(Penetrates)]);
    }

    #[test]
    fn stale_batch_cannot_resurrect_old_rows_and_zero_neut_is_valid() {
        let mut monitor = OutgoingMonitor::default();
        monitor.apply(&parse_text(
            "[ 2026.12.17 00:00:01 ] (combat) 100 to Enemy - Mega Pulse Laser II - Hits\n", None), time(30));
        assert_eq!(monitor.shot_slots(false), [None; SHOT_SLOTS]);
        monitor.apply(&parse_text(
            "[ 2026.12.17 00:00:30 ] (combat) <color=0xff7fffff><b>0 GJ</b> energy neutralized Enemy - Heavy Abyssal Energy Neutralizer\n", None), time(30));
        assert_eq!(monitor.neut_slots(false)[4], Some(0.0));
        monitor.clear();
        assert_eq!(monitor.neut_slots(false), [None; NEUT_SLOTS]);
    }
}
