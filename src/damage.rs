//! Incoming damage totals for the current encounter. A global damage-free
//! interval ends the encounter; individual hits never age out of the totals.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};
use eve_log_parser::canonical_type_name;
use crate::neutralizer::timestamp_millis;

pub const MIN_DAMAGE_RESET_SECS: u64 = 10;
pub const MAX_DAMAGE_RESET_SECS: u64 = 300;
pub const DEFAULT_DAMAGE_RESET_SECS: u64 = 60;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DamageSource {
    pilot: String,
    ship: Option<String>,
}

impl DamageSource {
    pub fn new(pilot: &str, ship: Option<&str>) -> Self {
        Self {
            pilot: pilot.to_lowercase(),
            ship: ship.map(|name| canonical_type_name(name).unwrap_or(name).trim().to_lowercase()),
        }
    }
}

/// Use the same calendar epoch as timestamp_millis to compare UTC log
/// timestamps with the current time, including across midnight.
pub fn utc_now_millis() -> i64 {
    let epoch = timestamp_millis("1970.01.01 00:00:00").expect("valid Unix epoch");
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    epoch + elapsed.as_millis() as i64
}

fn reset_interval_ms(reset_secs: u64) -> i64 {
    reset_secs.clamp(MIN_DAMAGE_RESET_SECS, MAX_DAMAGE_RESET_SECS) as i64 * 1000
}

#[derive(Default)]
pub struct DamageSession {
    by_source: HashMap<DamageSource, f64>,
    total: f64,
    first_hit_ms: Option<i64>,
    last_hit_ms: Option<i64>,
}

impl DamageSession {
    pub fn clear(&mut self) {
        self.by_source.clear();
        self.total = 0.0;
        self.first_hit_ms = None;
        self.last_hit_ms = None;
    }

    /// Check only for global inactivity. No hit is removed individually,
    /// and a check before the deadline leaves the totals entirely unchanged.
    pub fn expire(&mut self, now_ms: i64, reset_secs: u64) {
        if self.last_hit_ms.is_some_and(|last| now_ms.saturating_sub(last) >= reset_interval_ms(reset_secs)) {
            self.clear();
        }
    }

    /// Consecutive positive incoming hits belong to the same encounter until
    /// a global silence reaches the configured timeout. The caller delivers
    /// all ships' hits in timestamp order, irrespective of card display order.
    pub fn record(&mut self, now_ms: i64, time_ms: i64, source: DamageSource, amount: f64, reset_secs: u64) {
        if !amount.is_finite() || amount <= 0.0 || time_ms > now_ms + 5_000 {
            return;
        }

        // A delayed batch can span several encounters. Reset at the actual
        // gap between hits, not just at the application's polling time.
        self.expire(time_ms, reset_secs);
        // Ignore an out-of-order hit from before the current encounter.
        if self.first_hit_ms.is_some_and(|first| time_ms < first) {
            return;
        }
        self.first_hit_ms.get_or_insert(time_ms);
        self.last_hit_ms = Some(self.last_hit_ms.map_or(time_ms, |last| last.max(time_ms)));
        *self.by_source.entry(source).or_default() += amount;
        self.total += amount;
    }

    /// Complete a pilot-only identity without changing total damage or the
    /// time of the last hit. Do not merge any other known hull.
    pub fn resolve_unknown_ship(&mut self, pilot: &str, ship: &str) {
        let unknown = DamageSource::new(pilot, None);
        let known = DamageSource::new(pilot, Some(ship));
        if let Some(amount) = self.by_source.remove(&unknown) {
            *self.by_source.entry(known).or_default() += amount;
        }
    }

    pub fn total(&self) -> f64 {
        self.total
    }

    pub fn amount(&self, source: &DamageSource) -> f64 {
        self.by_source.get(source).copied().unwrap_or(0.0)
    }

    pub fn share_percent(&self, source: &DamageSource) -> f64 {
        if self.total > 0.0 {
            self.amount(source) / self.total * 100.0
        } else {
            0.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_stay_frozen_until_the_global_deadline() {
        let mut session = DamageSession::default();
        let a = DamageSource::new("Alpha", Some("Nightmare"));
        let b = DamageSource::new("Beta", Some("Vargur"));
        session.record(5_000, 0, a.clone(), 750.0, 10);
        session.record(5_000, 5_000, b.clone(), 250.0, 10);
        for now in [9_999, 10_000, 14_999] {
            session.expire(now, 10);
            assert_eq!(session.total(), 1000.0);
            assert_eq!(session.share_percent(&a), 75.0);
            assert_eq!(session.share_percent(&b), 25.0);
        }
        session.expire(15_000, 10);
        assert_eq!(session.total(), 0.0);
        assert_eq!(session.share_percent(&a), 0.0);
        assert_eq!(session.share_percent(&b), 0.0);
        session.record(16_000, 16_000, b.clone(), 90.0, 10);
        assert_eq!(session.total(), 90.0);
        assert_eq!(session.share_percent(&b), 100.0);
    }

    #[test]
    fn continuous_fire_does_not_age_out_earlier_damage() {
        let mut session = DamageSession::default();
        let a = DamageSource::new("Alpha", None);
        let b = DamageSource::new("Beta", None);
        session.record(0, 0, a.clone(), 100.0, 10);
        for sec in (5..=600).step_by(5) {
            session.record(sec * 1000, sec * 1000, b.clone(), 10.0, 10);
        }
        assert_eq!(session.amount(&a), 100.0);
        assert_eq!(session.amount(&b), 1200.0);
        assert_eq!(session.total(), 1300.0);
    }

    #[test]
    fn only_real_incoming_damage_extends_the_deadline() {
        let mut session = DamageSession::default();
        let a = DamageSource::new("Alpha", None);
        let b = DamageSource::new("Beta", None);
        session.record(0, 0, a.clone(), 100.0, 10);
        for amount in [0.0, -50.0, f64::NAN, f64::INFINITY] {
            session.record(9_000, 9_000, b.clone(), amount, 10);
        }
        session.expire(10_000, 10);
        assert_eq!(session.total(), 0.0);
        session.record(12_000, 12_000, a.clone(), 50.0, 10);
        session.record(12_000, 12_000, a.clone(), 50.0, 10);
        assert_eq!(session.amount(&a), 100.0);
        assert_eq!(session.share_percent(&a), 100.0);
    }

    #[test]
    fn gaps_within_a_read_batch_start_a_new_session() {
        let mut session = DamageSession::default();
        let a = DamageSource::new("Alpha", None);
        let b = DamageSource::new("Beta", None);
        session.record(25_000, 0, a.clone(), 900.0, 10);
        session.record(25_000, 10_000, b.clone(), 100.0, 10);
        session.record(25_000, 18_000, a.clone(), 300.0, 10);
        session.record(25_000, 25_000, b.clone(), 100.0, 10);
        assert_eq!(session.total(), 500.0);
        assert_eq!(session.amount(&a), 300.0);
        assert_eq!(session.amount(&b), 200.0);
        // An older, out-of-order hit from the old session must not revive it.
        session.record(25_000, 1_000, a.clone(), 500.0, 10);
        assert_eq!(session.total(), 500.0);
    }

    #[test]
    fn changing_timeout_does_not_reweight_or_restore_damage() {
        let mut session = DamageSession::default();
        let a = DamageSource::new("Alpha", None);
        session.record(0, 0, a.clone(), 500.0, 60);
        session.expire(25_000, 300);
        assert_eq!(session.amount(&a), 500.0);
        session.expire(25_000, 10);
        assert_eq!(session.total(), 0.0);
        session.expire(25_000, 300);
        assert_eq!(session.total(), 0.0);
    }

    #[test]
    fn known_hulls_stay_separate_and_identity_resolution_does_not_extend_timeout() {
        let mut session = DamageSession::default();
        let old = DamageSource::new("Alpha", Some("Nightmare"));
        let current = DamageSource::new("Alpha", Some("Vargur"));
        let unknown = DamageSource::new("ALPHA", None);
        session.record(0, 0, old.clone(), 600.0, 10);
        session.record(0, 0, current.clone(), 300.0, 10);
        session.record(0, 0, unknown, 100.0, 10);
        session.resolve_unknown_ship("Alpha", "Vargur");
        assert_eq!(session.total(), 1000.0);
        assert_eq!(session.share_percent(&old), 60.0);
        assert_eq!(session.share_percent(&current), 40.0);
        session.expire(10_000, 10);
        assert_eq!(session.share_percent(&current), 0.0);
    }
}
