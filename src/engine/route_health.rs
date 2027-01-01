//! Honest route health for the UI and the failover supervisors.
//!
//! The status file used to say "ready" as long as the engine process was
//! alive, even when exit probes through the tunnel were timing out or the
//! route had become several times slower than its baseline. This module is
//! the shared, pure state machine that turns individual probe results into
//! a small, honestly-labelled health contract:
//!
//! * `healthy` — probes succeed near the learned baseline;
//! * `degraded` — two consecutive probes were much slower than baseline;
//! * `switching` — a replacement route/core is being verified;
//! * `down` — two consecutive probes failed (timeouts/refusals).
//!
//! Hysteresis keeps a single jittery sample from flapping the UI: slow
//! needs two consecutive slow probes, recovery needs two consecutive good
//! probes, and the baseline EWMA only learns from non-slow samples.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

/// Wire contract for `route_health.state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteState {
    Healthy,
    Degraded,
    Switching,
    Down,
}

impl RouteState {
    pub fn as_str(self) -> &'static str {
        match self {
            RouteState::Healthy => "healthy",
            RouteState::Degraded => "degraded",
            RouteState::Switching => "switching",
            RouteState::Down => "down",
        }
    }
}

/// Health snapshot published in every status file once a route is ready.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteHealth {
    pub state: RouteState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Last successful probe latency in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
    /// Learned baseline latency in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_ms: Option<u64>,
    /// Consecutive failed probes.
    #[serde(default)]
    pub failures: u32,
    /// Successful failover switches in this session.
    #[serde(default)]
    pub switches: u32,
    /// Unix seconds when the current state was entered.
    pub since: u64,
}

impl RouteHealth {
    pub fn healthy(now: u64) -> Self {
        Self {
            state: RouteState::Healthy,
            reason: None,
            latency_ms: None,
            baseline_ms: None,
            failures: 0,
            switches: 0,
            since: now,
        }
    }
}

/// Hysteresis-based quality watchdog. One instance owns one active route.
#[derive(Debug, Clone)]
pub struct Watchdog {
    state: RouteState,
    reason: Option<String>,
    latency_ms: Option<u64>,
    baseline: Option<f64>,
    failures: u32,
    failed_streak: u32,
    slow_streak: u32,
    good_streak: u32,
    switches: u32,
    since: u64,
}

impl Watchdog {
    pub fn new(now: u64) -> Self {
        Self {
            state: RouteState::Healthy,
            reason: None,
            latency_ms: None,
            baseline: None,
            failures: 0,
            failed_streak: 0,
            slow_streak: 0,
            good_streak: 0,
            switches: 0,
            since: now,
        }
    }

    /// Slow threshold: a 1500 ms floor relative to the learned baseline.
    fn slow_threshold(&self) -> f64 {
        self.baseline.map_or(1500.0, |b| (b * 3.5).max(1500.0))
    }

    /// Feed one probe result. `Ok(ms)` is a successful exit probe latency;
    /// `Err(())` is a timeout/refusal.
    pub fn observe(&mut self, now: u64, result: Result<u64, ()>) -> RouteHealth {
        match result {
            Err(()) => {
                self.failures = self.failures.saturating_add(1);
                self.failed_streak = self.failed_streak.saturating_add(1);
                self.slow_streak = 0;
                self.good_streak = 0;
                self.latency_ms = None;
                if self.failed_streak >= 2 && self.state != RouteState::Switching {
                    if self.state != RouteState::Down {
                        self.state = RouteState::Down;
                        self.reason = Some("timeouts".into());
                        self.since = now;
                    }
                }
            }
            Ok(ms) => {
                self.latency_ms = Some(ms);
                self.failures = 0;
                self.failed_streak = 0;
                let slow = (ms as f64) > self.slow_threshold();
                if slow {
                    self.slow_streak = self.slow_streak.saturating_add(1);
                    self.good_streak = 0;
                    if self.slow_streak >= 2
                        && matches!(self.state, RouteState::Healthy | RouteState::Degraded)
                    {
                        if self.state != RouteState::Degraded {
                            self.state = RouteState::Degraded;
                            self.reason = Some("slow".into());
                            self.since = now;
                        }
                    }
                } else {
                    self.slow_streak = 0;
                    self.good_streak = self.good_streak.saturating_add(1);
                    if let Some(baseline) = self.baseline.as_mut() {
                        *baseline += ((ms as f64) - *baseline) / 8.0;
                    } else {
                        self.baseline = Some(ms as f64);
                    }
                    if self.good_streak >= 2
                        && matches!(self.state, RouteState::Degraded | RouteState::Down)
                    {
                        self.state = RouteState::Healthy;
                        self.reason = None;
                        self.since = now;
                    }
                }
            }
        }
        self.current()
    }

    /// Enter the `switching` state while a replacement is verified.
    pub fn begin_switch(&mut self, now: u64) -> RouteHealth {
        self.state = RouteState::Switching;
        self.reason = Some("switching".into());
        self.latency_ms = None;
        self.failures = 0;
        self.failed_streak = 0;
        self.slow_streak = 0;
        self.good_streak = 0;
        self.since = now;
        self.current()
    }

    /// A verified replacement is live. Resets the learned baseline so the
    /// new route's own latency becomes the reference.
    pub fn finish_switch(&mut self, now: u64, latency: Option<u64>) -> RouteHealth {
        self.switches = self.switches.saturating_add(1);
        self.state = RouteState::Healthy;
        self.reason = None;
        self.latency_ms = latency;
        self.baseline = latency.map(|ms| ms as f64);
        self.failures = 0;
        self.failed_streak = 0;
        self.slow_streak = 0;
        self.good_streak = 0;
        self.since = now;
        self.current()
    }

    /// Replacement search ended without a new route. Restore the state
    /// that triggered the attempt (normally `degraded`/`slow`).
    pub fn abort_switch(&mut self, now: u64, state: RouteState, reason: &str) -> RouteHealth {
        self.state = state;
        self.reason = Some(reason.to_owned());
        self.latency_ms = None;
        if state == RouteState::Down {
            // A dead route stays reported as having consecutive failures,
            // matching the failure count that triggered the switch.
            self.failures = self.failures.max(2);
        } else {
            self.failures = 0;
        }
        self.failed_streak = 0;
        self.slow_streak = 0;
        self.good_streak = 0;
        self.since = now;
        self.current()
    }

    /// The active core exited unexpectedly.
    pub fn force_down(&mut self, now: u64, reason: &str) -> RouteHealth {
        self.state = RouteState::Down;
        self.reason = Some(reason.to_owned());
        self.latency_ms = None;
        self.failures = self.failures.saturating_add(1);
        self.failed_streak = self.failed_streak.max(2);
        self.slow_streak = 0;
        self.good_streak = 0;
        self.since = now;
        self.current()
    }

    pub fn current(&self) -> RouteHealth {
        RouteHealth {
            state: self.state,
            reason: self.reason.clone(),
            latency_ms: self.latency_ms,
            baseline_ms: self.baseline.map(|b| b.round() as u64),
            failures: self.failures,
            switches: self.switches,
            since: self.since,
        }
    }
}

static CURRENT: Mutex<Option<RouteHealth>> = Mutex::new(None);

/// Process-wide last route health, for engines whose status writers do not
/// own a watchdog directly (Tor, Aether, Psiphon, non-proxy sidecars).
pub fn current() -> Option<RouteHealth> {
    CURRENT.lock().ok().and_then(|guard| guard.clone())
}

pub fn set(health: RouteHealth) {
    if let Ok(mut guard) = CURRENT.lock() {
        *guard = Some(health);
    }
}

pub fn clear() {
    if let Ok(mut guard) = CURRENT.lock() {
        *guard = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_failure_only_counts_and_two_failures_mark_down() {
        let mut wd = Watchdog::new(100);
        assert_eq!(wd.observe(110, Ok(100)).state, RouteState::Healthy);
        let one = wd.observe(120, Err(()));
        assert_eq!(one.state, RouteState::Healthy);
        assert_eq!(one.failures, 1);
        let two = wd.observe(130, Err(()));
        assert_eq!(two.state, RouteState::Down);
        assert_eq!(two.reason.as_deref(), Some("timeouts"));
        assert_eq!(two.failures, 2);
        assert_eq!(two.since, 130);
        // Two consecutive good probes recover the route.
        assert_eq!(wd.observe(140, Ok(90)).state, RouteState::Down);
        let back = wd.observe(150, Ok(95));
        assert_eq!(back.state, RouteState::Healthy);
        assert_eq!(back.failures, 0);
        assert!(back.reason.is_none());
    }

    #[test]
    fn two_slow_probes_degrade_and_two_good_probes_recover() {
        let mut wd = Watchdog::new(0);
        for _ in 0..4 {
            wd.observe(10, Ok(100));
        }
        assert_eq!(wd.current().baseline_ms, Some(100));
        // A single slow sample does not degrade.
        let one = wd.observe(20, Ok(1600));
        assert_eq!(one.state, RouteState::Healthy);
        // Baseline must not learn from the slow probe.
        assert_eq!(one.baseline_ms, Some(100));
        let two = wd.observe(30, Ok(1700));
        assert_eq!(two.state, RouteState::Degraded);
        assert_eq!(two.reason.as_deref(), Some("slow"));
        // One good probe is not enough, two recover.
        assert_eq!(wd.observe(40, Ok(110)).state, RouteState::Degraded);
        let back = wd.observe(50, Ok(105));
        assert_eq!(back.state, RouteState::Healthy);
        // Recovery samples feed the EWMA (100 -> 101.25 -> ~101.7).
        assert!(
            (100..=105).contains(&back.baseline_ms.unwrap()),
            "baseline drifted unexpectedly: {:?}",
            back.baseline_ms
        );
    }

    #[test]
    fn switching_and_finish_reset_the_baseline_and_count_switches() {
        let mut wd = Watchdog::new(10);
        for _ in 0..3 {
            wd.observe(20, Ok(120));
        }
        let switching = wd.begin_switch(30);
        assert_eq!(switching.state, RouteState::Switching);
        assert_eq!(switching.reason.as_deref(), Some("switching"));
        // Observations during a switch do not cancel the switch state.
        assert_eq!(wd.observe(35, Ok(100)).state, RouteState::Switching);
        let done = wd.finish_switch(40, Some(250));
        assert_eq!(done.state, RouteState::Healthy);
        assert_eq!(done.switches, 1);
        assert_eq!(done.baseline_ms, Some(250));
        let aborted = wd.abort_switch(50, RouteState::Degraded, "slow");
        assert_eq!(aborted.state, RouteState::Degraded);
        assert_eq!(aborted.reason.as_deref(), Some("slow"));
        let down = wd.abort_switch(60, RouteState::Down, "timeouts");
        assert_eq!(down.state, RouteState::Down);
        assert_eq!(down.failures, 2);
    }

    #[test]
    fn serialized_contract_is_snake_case_with_optional_fields() {
        let mut wd = Watchdog::new(7);
        wd.observe(8, Ok(80));
        let value = serde_json::to_value(wd.current()).unwrap();
        assert_eq!(value["state"], "healthy");
        assert_eq!(value["latency_ms"], 80);
        assert_eq!(value["baseline_ms"], 80);
        assert_eq!(value["failures"], 0);
        assert_eq!(value["switches"], 0);
        assert_eq!(value["since"], 7);
        assert!(value.get("reason").is_none());
        let parsed: RouteHealth = serde_json::from_value(serde_json::json!({
            "state": "down", "failures": 2, "switches": 1, "since": 9
        }))
        .unwrap();
        assert_eq!(parsed.state, RouteState::Down);
    }
}
