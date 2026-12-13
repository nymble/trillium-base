// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Audio device recovery: restart WirePlumber on request ("Restart audio devices") and a
//! one-time, rate-limited automatic nudge when a USB sound card stays unclaimed by
//! PipeWire. Never touches any volume: WirePlumber keeps its own stored state.

use std::collections::BTreeMap;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;

/// The session manager unit restarted by a recovery (user systemd).
pub const UNIT: &str = "wireplumber.service";
/// A USB card unclaimed this long counts as stuck (a hot-plug normally settles sooner).
pub const STUCK_MS: u64 = 10_000;
/// After an automatic nudge, wait at least this long before any other automatic nudge.
pub const COOLDOWN_MS: u64 = 10 * 60 * 1000;
/// Still stuck this long after its nudge: report once that a replug is needed.
pub const GIVE_UP_MS: u64 = 30_000;
/// How long to wait for the unit to be active again after a restart.
const ACTIVE_WAIT: Duration = Duration::from_secs(10);
/// How long to wait for unclaimed cards to be taken up after the unit is active.
const SETTLE_WAIT: Duration = Duration::from_secs(8);

/// A kernel sound card: number and ALSA id (a replug may change the number: new episode).
pub type CardKey = (u32, String);

#[derive(Clone, Debug)]
struct Track {
    since_ms: u64,
    nudged: bool,
    nudged_at_ms: u64,
    gave_up: bool,
}

/// What one observation asks the caller to do.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    /// Restart WirePlumber once now for these stuck cards.
    pub nudge: Vec<CardKey>,
    /// Still stuck after their nudge: tell the person to replug (reported once).
    pub gave_up: Vec<CardKey>,
    /// Were nudged and are now set up (or gone).
    pub recovered: Vec<CardKey>,
}

/// Pure state machine for the automatic nudge. Times are milliseconds on any monotonic clock.
/// Rules: a card must stay unclaimed for more than STUCK_MS; each stuck episode gets at most
/// one nudge; automatic nudges are at least COOLDOWN_MS apart; nothing happens while busy
/// (a take is recording or a restart is running); an episode ends when the card is claimed
/// or unplugged.
#[derive(Clone, Debug, Default)]
pub struct NudgeMachine {
    cards: BTreeMap<CardKey, Track>,
    last_nudge_ms: Option<u64>,
}

impl NudgeMachine {
    pub fn observe(&mut self, now_ms: u64, unclaimed: &[CardKey], busy: bool) -> Step {
        let mut step = Step::default();
        let gone: Vec<CardKey> = self
            .cards
            .keys()
            .filter(|k| !unclaimed.contains(k))
            .cloned()
            .collect();
        for k in gone {
            if let Some(t) = self.cards.remove(&k) {
                if t.nudged {
                    step.recovered.push(k);
                }
            }
        }
        for k in unclaimed {
            self.cards.entry(k.clone()).or_insert(Track {
                since_ms: now_ms,
                nudged: false,
                nudged_at_ms: 0,
                gave_up: false,
            });
        }
        for (k, t) in self.cards.iter_mut() {
            if t.nudged && !t.gave_up && now_ms.saturating_sub(t.nudged_at_ms) >= GIVE_UP_MS {
                t.gave_up = true;
                step.gave_up.push(k.clone());
            }
        }
        if busy {
            return step;
        }
        let cooled = self
            .last_nudge_ms
            .is_none_or(|t| now_ms.saturating_sub(t) >= COOLDOWN_MS);
        if !cooled {
            return step;
        }
        let stuck: Vec<CardKey> = self
            .cards
            .iter()
            .filter(|(_, t)| !t.nudged && now_ms.saturating_sub(t.since_ms) > STUCK_MS)
            .map(|(k, _)| k.clone())
            .collect();
        if !stuck.is_empty() {
            for k in &stuck {
                if let Some(t) = self.cards.get_mut(k) {
                    t.nudged = true;
                    t.nudged_at_ms = now_ms;
                }
            }
            self.last_nudge_ms = Some(now_ms);
            step.nudge = stuck;
        }
        step
    }

    /// A manual restart counts as the nudge for every card stuck now and starts the cooldown.
    pub fn note_manual(&mut self, now_ms: u64) {
        for t in self.cards.values_mut() {
            if !t.nudged {
                t.nudged = true;
                t.nudged_at_ms = now_ms;
            }
        }
        self.last_nudge_ms = Some(now_ms);
    }

    /// Cards being tracked (unclaimed now).
    pub fn tracking(&self) -> usize {
        self.cards.len()
    }

    /// Some tracked card may still need a nudge (poll faster).
    pub fn pending(&self) -> bool {
        self.cards.values().any(|t| !t.nudged)
    }

    pub fn json(&self, now_ms: u64) -> serde_json::Value {
        serde_json::json!({
            "stuck_after_s": STUCK_MS / 1000,
            "cooldown_s": COOLDOWN_MS / 1000,
            "cooldown_left_s": self.last_nudge_ms.map(|t| COOLDOWN_MS.saturating_sub(now_ms.saturating_sub(t)) / 1000).unwrap_or(0),
            "cards": self.cards.iter().map(|((n, id), t)| serde_json::json!({
                "card": n, "id": id, "unclaimed_s": now_ms.saturating_sub(t.since_ms) / 1000,
                "nudged": t.nudged, "gave_up": t.gave_up,
            })).collect::<Vec<_>>(),
        })
    }
}

/// The user systemd operations a restart needs (a fake in tests).
pub trait Units {
    fn restart(&self, unit: &str) -> Result<(), String>;
    fn is_active(&self, unit: &str) -> bool;
}

/// User systemd (systemctl --user) with a hard timeout and no password prompt.
pub struct SystemdUser;

impl Units for SystemdUser {
    fn restart(&self, unit: &str) -> Result<(), String> {
        let o = Command::new("timeout")
            .args([
                "15",
                "systemctl",
                "--user",
                "--no-ask-password",
                "restart",
                unit,
            ])
            .output()
            .map_err(|e| format!("systemctl --user restart {unit}: {e}"))?;
        if o.status.success() {
            Ok(())
        } else {
            Err(format!(
                "systemctl --user restart {unit}: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            ))
        }
    }
    fn is_active(&self, unit: &str) -> bool {
        Command::new("timeout")
            .args(["4", "systemctl", "--user", "is-active", "--quiet", unit])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Report {
    pub ok: bool,
    /// "manual" or "auto".
    pub trigger: String,
    pub unit: String,
    pub active: bool,
    pub took_ms: u64,
    pub unclaimed_before: Vec<u32>,
    pub unclaimed_after: Vec<u32>,
    pub message: String,
    pub at_unix: i64,
}

static BUSY: AtomicBool = AtomicBool::new(false);
static LAST: Mutex<Option<Report>> = Mutex::new(None);
static MACHINE: Mutex<Option<(Instant, NudgeMachine)>> = Mutex::new(None);

/// A restart is running now.
pub fn busy() -> bool {
    BUSY.load(Ordering::Acquire)
}

pub fn last() -> Option<Report> {
    LAST.lock().unwrap().clone()
}

/// Runs a closure on the shared nudge machine with the machine's clock (ms since first use).
pub fn with_machine<T>(f: impl FnOnce(&mut NudgeMachine, u64) -> T) -> T {
    let mut g = MACHINE.lock().unwrap();
    let (t0, m) = g.get_or_insert_with(|| (Instant::now(), NudgeMachine::default()));
    let now = t0.elapsed().as_millis() as u64;
    f(m, now)
}

struct BusyGuard;
impl Drop for BusyGuard {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

/// Restart WirePlumber, wait for it to be active and for stuck cards to be taken up, and
/// report. Only one restart runs at a time. The probe lists unclaimed USB card numbers.
pub fn restart_devices(
    units: &dyn Units,
    unclaimed: &dyn Fn() -> Vec<u32>,
    sleep: &dyn Fn(Duration),
    trigger: &str,
) -> Result<Report, String> {
    if BUSY.swap(true, Ordering::AcqRel) {
        return Err("audio devices are already being restarted".into());
    }
    let _g = BusyGuard;
    let r = restart_inner(units, unclaimed, sleep, trigger);
    *LAST.lock().unwrap() = Some(r.clone());
    Ok(r)
}

fn restart_inner(
    units: &dyn Units,
    unclaimed: &dyn Fn() -> Vec<u32>,
    sleep: &dyn Fn(Duration),
    trigger: &str,
) -> Report {
    let t0 = Instant::now();
    let before = unclaimed();
    let mut rep = Report {
        ok: false,
        trigger: trigger.to_string(),
        unit: UNIT.to_string(),
        active: false,
        took_ms: 0,
        unclaimed_before: before,
        unclaimed_after: vec![],
        message: String::new(),
        at_unix: crate::timefmt::now_secs(),
    };
    if let Err(e) = units.restart(UNIT) {
        rep.message = e;
        rep.active = units.is_active(UNIT);
        rep.took_ms = t0.elapsed().as_millis() as u64;
        return rep;
    }
    let step = Duration::from_millis(250);
    let mut waited = Duration::ZERO;
    while !units.is_active(UNIT) && waited < ACTIVE_WAIT {
        sleep(step);
        waited += step;
    }
    rep.active = units.is_active(UNIT);
    if !rep.active {
        rep.message = format!(
            "{UNIT} did not come back within {} s",
            ACTIVE_WAIT.as_secs()
        );
        rep.unclaimed_after = unclaimed();
        rep.took_ms = t0.elapsed().as_millis() as u64;
        return rep;
    }
    let step = Duration::from_millis(500);
    let mut waited = Duration::ZERO;
    let mut after = unclaimed();
    while !after.is_empty() && waited < SETTLE_WAIT {
        sleep(step);
        waited += step;
        after = unclaimed();
    }
    rep.ok = true;
    rep.message = if after.is_empty() {
        "audio devices restarted; every USB sound card is set up".into()
    } else {
        format!(
            "audio devices restarted, but sound card {} is still not set up; replug it",
            after
                .iter()
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    rep.unclaimed_after = after;
    rep.took_ms = t0.elapsed().as_millis() as u64;
    rep
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    fn k(n: u32) -> CardKey {
        (n, format!("USB{n}"))
    }

    #[test]
    fn transient_hotplug_under_ten_seconds_is_left_alone() {
        let mut m = NudgeMachine::default();
        assert_eq!(m.observe(0, &[k(4)], false), Step::default());
        assert_eq!(m.observe(9_000, &[k(4)], false), Step::default());
        assert_eq!(m.observe(10_000, &[k(4)], false), Step::default());
        // claimed in time: the episode ends with no nudge and nothing to report
        assert_eq!(m.observe(11_000, &[], false), Step::default());
        assert_eq!(m.tracking(), 0);
    }

    #[test]
    fn stuck_card_gets_exactly_one_nudge() {
        let mut m = NudgeMachine::default();
        m.observe(0, &[k(4)], false);
        let s = m.observe(10_001, &[k(4)], false);
        assert_eq!(s.nudge, vec![k(4)]);
        for t in [12_000, 20_000, 39_000] {
            assert!(m.observe(t, &[k(4)], false).nudge.is_empty());
        }
        // long after the cooldown, the same episode still gets no second nudge
        let s = m.observe(10_001 + COOLDOWN_MS + 1, &[k(4)], false);
        assert!(s.nudge.is_empty());
        assert!(!m.pending());
    }

    #[test]
    fn still_stuck_after_nudge_gives_up_once() {
        let mut m = NudgeMachine::default();
        m.observe(0, &[k(4)], false);
        m.observe(11_000, &[k(4)], false);
        assert!(m
            .observe(11_000 + GIVE_UP_MS - 1, &[k(4)], false)
            .gave_up
            .is_empty());
        assert_eq!(
            m.observe(11_000 + GIVE_UP_MS, &[k(4)], false).gave_up,
            vec![k(4)]
        );
        assert!(m
            .observe(11_000 + GIVE_UP_MS + 5_000, &[k(4)], false)
            .gave_up
            .is_empty());
    }

    #[test]
    fn recovery_resets_and_a_new_episode_waits_for_the_cooldown() {
        let mut m = NudgeMachine::default();
        m.observe(0, &[k(4)], false);
        assert_eq!(m.observe(11_000, &[k(4)], false).nudge, vec![k(4)]);
        let s = m.observe(14_000, &[], false);
        assert_eq!(s.recovered, vec![k(4)]);
        assert_eq!(m.tracking(), 0);
        // stuck again soon after: rate limited, no restart loop
        m.observe(20_000, &[k(4)], false);
        assert!(m.observe(40_000, &[k(4)], false).nudge.is_empty());
        assert!(m.pending());
        // after the cooldown the new episode gets its one nudge
        assert_eq!(
            m.observe(11_000 + COOLDOWN_MS, &[k(4)], false).nudge,
            vec![k(4)]
        );
    }

    #[test]
    fn multiple_cards_share_one_nudge_and_the_cooldown() {
        let mut m = NudgeMachine::default();
        m.observe(0, &[k(4), k(5)], false);
        let s = m.observe(10_500, &[k(4), k(5)], false);
        assert_eq!(s.nudge, vec![k(4), k(5)]);
        // a third card stuck during the cooldown waits
        m.observe(12_000, &[k(4), k(5), k(6)], false);
        assert!(m
            .observe(30_000, &[k(4), k(5), k(6)], false)
            .nudge
            .is_empty());
        // card 4 recovers; only it is reported
        let s = m.observe(31_000, &[k(5), k(6)], false);
        assert_eq!(s.recovered, vec![k(4)]);
        let s = m.observe(10_500 + COOLDOWN_MS, &[k(5), k(6)], false);
        assert_eq!(s.nudge, vec![k(6)]);
    }

    #[test]
    fn busy_defers_the_nudge_and_manual_restart_counts_as_one() {
        let mut m = NudgeMachine::default();
        m.observe(0, &[k(4)], true);
        assert!(m.observe(20_000, &[k(4)], true).nudge.is_empty());
        assert_eq!(m.observe(21_000, &[k(4)], false).nudge, vec![k(4)]);
        let mut m = NudgeMachine::default();
        m.observe(0, &[k(7)], false);
        m.note_manual(5_000);
        assert!(m.observe(20_000, &[k(7)], false).nudge.is_empty());
        let j = m.json(20_000);
        assert_eq!(j["cards"][0]["nudged"], true);
    }

    struct Fake {
        fail: bool,
        restarts: Cell<u32>,
        active_after: Cell<u32>,
    }
    impl Units for Fake {
        fn restart(&self, _unit: &str) -> Result<(), String> {
            self.restarts.set(self.restarts.get() + 1);
            if self.fail {
                Err("denied".into())
            } else {
                Ok(())
            }
        }
        fn is_active(&self, _unit: &str) -> bool {
            let n = self.active_after.get();
            if n == 0 {
                true
            } else {
                self.active_after.set(n - 1);
                false
            }
        }
    }

    fn fake(fail: bool, active_after: u32) -> Fake {
        Fake {
            fail,
            restarts: Cell::new(0),
            active_after: Cell::new(active_after),
        }
    }

    #[test]
    fn restart_routine_waits_and_reports() {
        let f = fake(false, 2);
        let seq = RefCell::new(vec![vec![], vec![4], vec![4]]);
        let un = || seq.borrow_mut().pop().unwrap_or_default();
        let r = restart_devices(&f, &un, &|_| {}, "manual").unwrap();
        assert!(r.ok && r.active);
        assert_eq!(f.restarts.get(), 1);
        assert_eq!(r.unclaimed_before, vec![4]);
        assert!(r.unclaimed_after.is_empty());
        assert!(!busy());
        assert_eq!(last().unwrap().trigger, "manual");

        let f = fake(true, 0);
        let r = restart_devices(&f, &|| vec![3], &|_| {}, "auto").unwrap();
        assert!(!r.ok);
        assert!(r.message.contains("denied"));

        let f = fake(false, 1000);
        let r = restart_devices(&f, &Vec::new, &|_| {}, "manual").unwrap();
        assert!(!r.ok && !r.active);
        assert!(r.message.contains("did not come back"));

        let f = fake(false, 0);
        let r = restart_devices(&f, &|| vec![5], &|_| {}, "manual").unwrap();
        assert!(r.ok);
        assert_eq!(r.unclaimed_after, vec![5]);
        assert!(r.message.contains("replug"));
    }
}
