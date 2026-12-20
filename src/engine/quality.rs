//! Shared cost in milliseconds. Failed requests count even when a retry succeeds.
//! Lower is better. A historic score can influence a verified route, never admit one.
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub(super) struct Record {
    pub at: u64,
    pub quality: f64,
    pub failures: u32,
    deviation: f64,
    observations: u32,
    lost_at: u64,
}

pub(super) fn live(samples: &[f64], startup: f64, missed: usize) -> f64 {
    if samples.is_empty() {
        return f64::INFINITY;
    }
    let mean = samples.iter().sum::<f64>() / samples.len() as f64;
    let peak = samples.iter().copied().fold(0., f64::max);
    let jitter = samples.iter().map(|s| (s - mean).abs()).sum::<f64>() / samples.len() as f64;
    let loss = missed as f64 / (samples.len() + missed) as f64;
    mean + 0.6 * jitter + 0.4 * (peak - mean) + startup.min(30_000.) * 0.035 + loss * (1200. + mean)
}

impl Record {
    fn weight(&self, now: u64) -> f64 {
        match now.checked_sub(self.at) {
            Some(age) if age < 86400 => 0.5_f64.powf(age as f64 / 3600.),
            _ => 0.,
        }
    }

    pub fn estimate(&self, current: f64, now: u64) -> f64 {
        let decay = self.weight(now);
        if decay == 0. {
            return current;
        }
        let confidence = (self.observations.max(1) as f64 / 4.).min(1.);
        let trend = if self.quality > 0. {
            // Bound the influence of a different network or an old outlier.
            (self.quality - current).clamp(-current * 0.5, current + 250.) * 0.25 * confidence
                + self.deviation.min(1500.) * 0.35
        } else {
            0.
        };
        let cooldown = if self.lost_at > 0 && now.saturating_sub(self.lost_at) < 120 {
            1200.
        } else {
            0.
        };
        current + decay * (trend + f64::from(self.failures.min(5)) * 450. + cooldown)
    }

    pub fn observe(&mut self, value: Option<f64>, now: u64) {
        if self.weight(now) == 0. {
            *self = Self::default();
        }
        if let Some(value) = value {
            let alpha = if self.quality <= 0. {
                1.
            } else {
                1. - 0.65 * self.weight(now)
            };
            let delta = (value - self.quality).abs();
            self.deviation = (1. - alpha) * (self.deviation + alpha * delta);
            self.quality += (value - self.quality) * alpha;
            self.observations = self.observations.saturating_add(1);
            self.failures = self.failures.saturating_sub(1);
        } else {
            self.failures = self.failures.saturating_add(1).min(5);
        }
        self.at = now;
    }

    pub fn lost(&mut self, now: u64) {
        self.observe(None, now);
        self.lost_at = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stability_beats_bursts_and_timeouts() {
        let stable = live(&[125., 130., 135.], 100., 0);
        assert!(stable < live(&[20., 20., 260.], 100., 0));
        assert!(stable < live(&[30., 45.], 100., 1));
        assert!(!live(&[], 0., 1).is_finite());
    }
    #[test]
    fn cooldown_survives_a_success_then_expires() {
        let mut r = Record::default();
        r.lost(100);
        r.observe(Some(20.), 110);
        assert!(r.estimate(20., 111) > 1000.);
        assert_eq!(r.estimate(20., 230), 20.);
        assert_eq!(r.estimate(20., 90), 20.);
    }
    #[test]
    fn prior_schema_and_aging() {
        let r: Record = serde_json::from_str(r#"{"at":100,"quality":150,"failures":1}"#).unwrap();
        assert!(r.estimate(100., 100) > r.estimate(100., 3700));
        assert_eq!(r.estimate(100., 86500), 100.);
    }
}
