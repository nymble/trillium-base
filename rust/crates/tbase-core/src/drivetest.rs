// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Drive tests with human prompts (docs/drivetest.md): the in-person cases for the drive
//! manager (docs/storage.md), run as a step-by-step script. The script prompts the person
//! ("Unplug the drive now"), waits for and detects each event from what the drive manager
//! reports, checks the result and keeps a report.
//!
//! This module is the pure part: the cases, the steps, the conditions and the state machine
//! that decides what to do on each tick from an observation of the drive. The runner in tbased
//! feeds it observations and carries out the actions it asks for.
//!
//! Safety rules, enforced here and by the runner:
//! - Nothing in this module or the runner formats a drive, and no step writes a file to one.
//!   The only actions are the drive manager's own: attach, read-only check, eject, repair
//!   (after the person types the drive name), register read-only, forget.
//! - A drive whose name or file-system label is in [`PROTECTED`] is refused for every case.
//! - A run must be started by naming the drive again (`confirm`).

use serde::Serialize;
use serde_json::{json, Value};

/// Drives that tests never touch, compared ignoring case and punctuation.
pub const PROTECTED: &[&str] = &["5TB_01"];

fn squash(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase()
}

/// True when any of `names` (drive name, volume label) is protected, by the built-in list or
/// by `extra` (for example `TBASE_DRIVETEST_PROTECT=name1,name2`).
pub fn is_protected(names: &[&str], extra: &[String]) -> bool {
    names.iter().filter(|n| !n.trim().is_empty()).any(|n| {
        let n = squash(n);
        PROTECTED.iter().any(|p| squash(p) == n)
            || extra.iter().any(|p| !p.trim().is_empty() && squash(p) == n)
    })
}

// ------------------------------------------------------------------ cases

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Case {
    Unplug,
    FailedCheck,
    Repair,
    Exfat,
    Ext4,
    Ntfs,
}

impl Case {
    pub const ALL: [Case; 6] = [
        Case::Unplug,
        Case::FailedCheck,
        Case::Repair,
        Case::Exfat,
        Case::Ext4,
        Case::Ntfs,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Case::Unplug => "unplug",
            Case::FailedCheck => "failed-check",
            Case::Repair => "repair",
            Case::Exfat => "exfat",
            Case::Ext4 => "ext4",
            Case::Ntfs => "ntfs",
        }
    }
    pub fn parse(s: &str) -> Option<Case> {
        let s = s.trim().to_ascii_lowercase().replace('_', "-");
        Case::ALL
            .into_iter()
            .find(|c| c.id() == s || (s == "failedcheck" && *c == Case::FailedCheck))
    }
    pub fn title(self) -> &'static str {
        match self {
            Case::Unplug => "Unplug without Eject",
            Case::FailedCheck => "A drive that fails its check",
            Case::Repair => "Repair a damaged drive",
            Case::Exfat => "exFAT drive: attach, check, eject, unplug, plug back in",
            Case::Ext4 => "ext4 drive: attach, check, eject, unplug, plug back in",
            Case::Ntfs => "NTFS drive: refused safely, never written",
        }
    }
    /// What drive the person should bring.
    pub fn needs(self) -> &'static str {
        match self {
            Case::Unplug => "A registered drive. A spare is best: pulling a read-write drive can leave it needing a check.",
            Case::FailedCheck => "A registered spare drive with a damaged file system (for example pulled out during a write on a computer). Its files are not needed.",
            Case::Repair => "The same kind of damaged spare drive, registered. Repair rewrites file-system structures; its files are not needed.",
            Case::Exfat => "A registered exFAT drive.",
            Case::Ext4 => "A registered ext4 drive.",
            Case::Ntfs => "An NTFS drive that is plugged in but not registered. It is registered read-only for the test and forgotten again.",
        }
    }
    /// The file system the case needs, when it needs one.
    pub fn fs(self) -> Option<&'static [&'static str]> {
        match self {
            Case::Exfat => Some(&["exfat"]),
            Case::Ext4 => Some(&["ext4", "ext3", "ext2"]),
            Case::Ntfs => Some(&["ntfs", "ntfs3", "fuseblk"]),
            _ => None,
        }
    }
    /// The case works on a drive that is not registered yet.
    pub fn unregistered(self) -> bool {
        self == Case::Ntfs
    }
}

// ------------------------------------------------------------------ what the runner sees

/// One observation of the drive under test.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Obs {
    /// Connected (plugged in and seen by the system).
    pub present: bool,
    /// Registered with the drive manager.
    pub registered: bool,
    /// The drive manager's state, kebab-case (`online`, `read-only-fallback`, `removed`, ...).
    pub state: String,
    /// The operation running on it (check, eject, ...), if any.
    pub busy: Option<String>,
    pub fstype: String,
    /// The latest check: `Some(true)` clean, `Some(false)` problems found.
    pub check_clean: Option<bool>,
    /// When the latest check finished (unix seconds); tells a new check from an old one.
    pub check_at: u64,
    /// The drive manager's message for the drive.
    pub message: String,
    /// Mounted read-only right now (`None` when not mounted).
    pub read_only: Option<bool>,
}

/// What the runner should do for the script.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Act {
    Attach,
    /// The read-only file-system check.
    Check,
    /// Eject without powering the drive down, so unplugging is the person's step.
    Eject,
    /// Repair (only after the person typed the drive name).
    Repair,
    /// Register the (unregistered) drive read-only under a temporary name.
    Register,
    Forget,
}

impl Act {
    pub fn name(self) -> &'static str {
        match self {
            Act::Attach => "attach",
            Act::Check => "check",
            Act::Eject => "eject",
            Act::Repair => "repair",
            Act::Register => "register read-only",
            Act::Forget => "forget",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cond {
    Present(bool),
    Registered(bool),
    /// The drive manager is not running an operation on it.
    Idle,
    StateIn(&'static [&'static str]),
    /// The state is anything but these.
    StateNotIn(&'static [&'static str]),
    FsIn(&'static [&'static str]),
    /// The check that ran after this step began found no problems / problems.
    CheckClean(bool),
    /// Never mounted writable: not mounted, or mounted read-only.
    NotWritable,
}

impl Cond {
    pub fn eval(&self, o: &Obs, step_started: u64) -> bool {
        match self {
            Cond::Present(p) => o.present == *p,
            Cond::Registered(r) => o.registered == *r,
            Cond::Idle => o.busy.is_none(),
            Cond::StateIn(s) => s.contains(&o.state.as_str()),
            Cond::StateNotIn(s) => !s.contains(&o.state.as_str()),
            Cond::FsIn(f) => f.contains(&o.fstype.as_str()),
            Cond::CheckClean(c) => o.check_clean == Some(*c) && o.check_at >= step_started,
            Cond::NotWritable => o.read_only != Some(false),
        }
    }
    pub fn describe(&self) -> String {
        match self {
            Cond::Present(true) => "the drive to be plugged in".into(),
            Cond::Present(false) => "the drive to be unplugged".into(),
            Cond::Registered(true) => "the drive to be registered".into(),
            Cond::Registered(false) => "the drive to be unregistered".into(),
            Cond::Idle => "the unit to finish with the drive".into(),
            Cond::StateIn(s) => format!("the drive state to be {}", s.join(" or ")),
            Cond::StateNotIn(s) => format!("the drive state not to be {}", s.join(" or ")),
            Cond::FsIn(f) => format!("the file system to be {}", f.join(" or ")),
            Cond::CheckClean(true) => "a check with no problems".into(),
            Cond::CheckClean(false) => "a check that finds problems".into(),
            Cond::NotWritable => "the drive not to be mounted writable".into(),
        }
    }
}

// ------------------------------------------------------------------ steps

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// Do an action, then wait until the unit is done with it.
    Do(Act),
    /// Tell the person to do something, then wait to detect it.
    Human(Cond),
    /// Wait for the unit (no instruction to the person).
    Wait(Cond),
    /// Check something now.
    Expect(Cond),
    /// The person types this word (the drive name) to go ahead.
    Confirm(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnFail {
    /// Record it as a failure and carry on.
    Fail,
    /// Record a failure and end the run.
    Stop,
    /// A finding to report, not a failure.
    Note,
    /// End the run: the drive was not suitable for this case, so nothing was proven.
    Inconclusive,
}

#[derive(Clone, Debug)]
pub struct Step {
    pub id: &'static str,
    /// What the person (or the log) reads.
    pub text: String,
    pub kind: Kind,
    pub timeout_s: u64,
    pub on_fail: OnFail,
}

fn step(
    id: &'static str,
    text: impl Into<String>,
    kind: Kind,
    timeout_s: u64,
    on_fail: OnFail,
) -> Step {
    Step {
        id,
        text: text.into(),
        kind,
        timeout_s,
        on_fail,
    }
}

const MOUNTED: &[&str] = &["online", "read-only-fallback"];

/// The steps of a case. `writable` is whether the drive is registered read-write, `name` the
/// drive's name (what the person types to confirm a repair).
pub fn plan(case: Case, name: &str, writable: bool) -> Vec<Step> {
    use Cond::*;
    use Kind::*;
    use OnFail::*;
    let fs_label = case.fs().map(|f| f[0]).unwrap_or("");
    match case {
        Case::Exfat | Case::Ext4 => vec![
            step("plug-in", format!("Plug in the {fs_label} test drive. Use a spare drive, not the one your library lives on."), Human(Present(true)), 180, Stop),
            step("fs", format!("The drive's file system must be {fs_label}."), Expect(FsIn(case.fs().unwrap())), 0, Inconclusive),
            step("settle", "Waiting for the unit to finish with the drive…", Wait(Idle), 120, Stop),
            step("attach", "Attaching the drive (a read-only check first, then the mount)…", Do(Act::Attach), 180, Stop),
            step("mounted", "The drive should be online.", Wait(StateIn(MOUNTED)), 60, Stop),
            step("check", "Running the read-only file-system check…", Do(Act::Check), 600, Stop),
            step("check-clean", "The check should find no problems.", Expect(CheckClean(true)), 0, Fail),
            step("eject", "Ejecting the drive…", Do(Act::Eject), 180, Stop),
            step("ejected", "The unit should say the drive is safe to unplug.", Wait(StateIn(&["ejected"])), 60, Stop),
            step("unplug", "Safe to unplug. Unplug the drive now.", Human(Present(false)), 180, Stop),
            step("replug", "Plug the drive back in.", Human(Present(true)), 180, Stop),
            step("back", "Waiting for the unit to check and mount it again…", Wait(StateIn(MOUNTED)), 240, Stop),
            step("check-again", "Running the read-only check again…", Do(Act::Check), 600, Stop),
            step("check-again-clean", "The check should still find no problems.", Expect(CheckClean(true)), 0, Fail),
        ],
        Case::Unplug => vec![
            step("plug-in", "Plug in the drive to test. A spare drive is best.", Human(Present(true)), 180, Stop),
            step("settle", "Waiting for the unit to finish with the drive…", Wait(Idle), 120, Stop),
            step("attach", "Attaching the drive…", Do(Act::Attach), 180, Stop),
            step("mounted", "The drive should be online.", Wait(StateIn(MOUNTED)), 60, Stop),
            step("pull", "Pull the cable out now WITHOUT pressing Eject.", Human(Present(false)), 180, Stop),
            step("removed", "The unit should show the drive as removed without eject.", Expect(StateIn(&["removed"])), 0, Fail),
            step("replug", "Plug the drive back in.", Human(Present(true)), 180, Stop),
            step("back", "The unit should check the drive and mount it again…", Wait(StateIn(MOUNTED)), 240, Stop),
            step("check", "Running the read-only check…", Do(Act::Check), 600, Stop),
            step("check-clean", "The check after the unplug: clean means no damage, not clean means the drive needs Repair.", Expect(CheckClean(true)), 0, Note),
        ],
        Case::FailedCheck => {
            let mut v = vec![
                step("plug-in", "Plug in the damaged test drive. Use a spare whose files you do not need.", Human(Present(true)), 180, Stop),
                step("settle", "Waiting for the unit to finish with the drive…", Wait(Idle), 120, Stop),
                step("check", "Running the read-only file-system check…", Do(Act::Check), 600, Stop),
                step("check-finds", "The check should find problems. If it finds none, this drive is not damaged and the failed-check path was not exercised.", Expect(CheckClean(false)), 0, Inconclusive),
                step("eject", "Ejecting the drive…", Do(Act::Eject), 180, Stop),
                step("ejected", "The unit should say the drive is safe to unplug.", Wait(StateIn(&["ejected"])), 60, Stop),
                step("attach", "Attaching the drive again: the check runs first and the mount must follow the result…", Do(Act::Attach), 180, Stop),
            ];
            if writable {
                v.push(step("fallback", "A damaged read-write drive must be mounted read-only (read-only fallback).", Wait(StateIn(&["read-only-fallback"])), 60, Fail));
            } else {
                v.push(step("mounted-ro", "A damaged read-only drive is mounted read-only as registered.", Wait(StateIn(&["online"])), 60, Fail));
            }
            v.push(step("ro", "The drive must not be mounted writable.", Expect(NotWritable), 0, Fail));
            v
        }
        Case::Repair => vec![
            step("plug-in", "Plug in the damaged test drive. Use a spare whose files you do not need.", Human(Present(true)), 180, Stop),
            step("settle", "Waiting for the unit to finish with the drive…", Wait(Idle), 120, Stop),
            step("check", "Running the read-only file-system check first…", Do(Act::Check), 600, Stop),
            step("check-finds", "There must be something to repair: the check should find problems.", Expect(CheckClean(false)), 0, Inconclusive),
            step("confirm", format!("Repair rewrites file-system structures on this drive and can lose files. Type the drive name ({name}) to go ahead."), Confirm(name.to_string()), 300, Stop),
            step("repair", "Repairing the drive…", Do(Act::Repair), 900, Stop),
            step("mounted", "The unit should mount the drive again after the repair.", Wait(StateIn(MOUNTED)), 120, Stop),
            step("check-after", "Running the read-only check after the repair…", Do(Act::Check), 600, Stop),
            step("check-after-clean", "The check after the repair should find no problems.", Expect(CheckClean(true)), 0, Fail),
        ],
        Case::Ntfs => vec![
            step("plug-in", "Plug in the NTFS drive (not registered yet).", Human(Present(true)), 180, Stop),
            step("fs", "The drive's file system must be NTFS.", Expect(FsIn(case.fs().unwrap())), 0, Inconclusive),
            step("register", "Registering it read-only under a temporary name to see how the unit handles it…", Do(Act::Register), 120, Stop),
            step("settle", "Waiting for the unit to finish with the drive…", Wait(Idle), 120, Stop),
            step("refused", "The unit should refuse to mount NTFS (not supported) and say so.", Expect(StateNotIn(&["online", "read-only-fallback"])), 0, Fail),
            step("not-writable", "The drive must never be mounted writable.", Expect(NotWritable), 0, Fail),
            step("forget", "Forgetting the temporary registration (the drive's files are not touched)…", Do(Act::Forget), 120, Stop),
            step("forgotten", "The drive should be unregistered again.", Wait(Registered(false)), 60, Fail),
        ],
    }
}

// ------------------------------------------------------------------ run state

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    Pending,
    Active,
    Pass,
    Fail,
    Note,
    Skipped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    Pass,
    Fail,
    /// The drive was not suitable (for example not damaged for a failed-check test).
    Inconclusive,
    Aborted,
}

#[derive(Clone, Debug, Serialize)]
pub struct StepResult {
    pub id: &'static str,
    pub text: String,
    pub status: Status,
    pub note: String,
    pub started: u64,
    pub ended: u64,
}

#[derive(Clone, Debug)]
pub enum Tick {
    Idle,
    Do(Act),
}

#[derive(Clone, Debug)]
pub struct Run {
    pub case: Case,
    pub drive: String,
    pub uuid: String,
    pub started: u64,
    pub finished: u64,
    pub outcome: Option<Outcome>,
    steps: Vec<Step>,
    pub results: Vec<StepResult>,
    idx: usize,
    entered: bool,
    acted: bool,
    step_started: u64,
    confirmed: Option<String>,
    pub log: Vec<(u64, String)>,
}

impl Run {
    pub fn new(case: Case, name: &str, uuid: &str, writable: bool, now: u64) -> Run {
        let steps = plan(case, name, writable);
        let results = steps
            .iter()
            .map(|s| StepResult {
                id: s.id,
                text: s.text.clone(),
                status: Status::Pending,
                note: String::new(),
                started: 0,
                ended: 0,
            })
            .collect();
        let mut r = Run {
            case,
            drive: name.into(),
            uuid: uuid.into(),
            started: now,
            finished: 0,
            outcome: None,
            steps,
            results,
            idx: 0,
            entered: false,
            acted: false,
            step_started: now,
            confirmed: None,
            log: Vec::new(),
        };
        r.say(now, format!("started: {} on {name}", case.title()));
        r
    }

    fn say(&mut self, now: u64, s: impl Into<String>) {
        self.log.push((now, s.into()));
    }

    pub fn finished(&self) -> bool {
        self.outcome.is_some()
    }

    /// The person typed something for a Confirm step. Only the exact drive name counts.
    pub fn confirm(&mut self, text: &str) -> Result<(), String> {
        match self.steps.get(self.idx).map(|s| &s.kind) {
            Some(Kind::Confirm(word)) if self.outcome.is_none() => {
                if text.trim() == word {
                    self.confirmed = Some(text.trim().to_string());
                    Ok(())
                } else {
                    Err(format!(
                        "Type the drive name exactly ({word}) to go ahead, or abort the test."
                    ))
                }
            }
            _ => Err("The test is not waiting for a confirmation.".into()),
        }
    }

    pub fn abort(&mut self, now: u64, why: &str) {
        if self.outcome.is_some() {
            return;
        }
        if let Some(r) = self.results.get_mut(self.idx) {
            if r.status == Status::Active {
                r.status = Status::Skipped;
                r.note = why.into();
                r.ended = now;
            }
        }
        self.say(now, format!("aborted: {why}"));
        self.end(now, Outcome::Aborted);
    }

    fn end(&mut self, now: u64, o: Outcome) {
        for r in self.results.iter_mut().skip(self.idx + 1) {
            if r.status == Status::Pending {
                r.status = Status::Skipped;
            }
        }
        self.outcome = Some(o);
        self.finished = now;
    }

    fn complete(&mut self, now: u64, ok: bool, note: String) {
        let on_fail = self.steps[self.idx].on_fail;
        let status = match (ok, on_fail) {
            (true, _) => Status::Pass,
            (false, OnFail::Note) => Status::Note,
            (false, _) => Status::Fail,
        };
        let r = &mut self.results[self.idx];
        r.status = status;
        r.note = note.clone();
        r.ended = now;
        let text = self.steps[self.idx].text.clone();
        self.say(
            now,
            format!(
                "{}: {}{}",
                match status {
                    Status::Pass => "ok",
                    Status::Note => "note",
                    _ => "FAILED",
                },
                text,
                if note.is_empty() {
                    String::new()
                } else {
                    format!(" ({note})")
                }
            ),
        );
        if !ok && matches!(on_fail, OnFail::Stop) {
            return self.end(now, Outcome::Fail);
        }
        if !ok && matches!(on_fail, OnFail::Inconclusive) {
            return self.end(now, Outcome::Inconclusive);
        }
        self.idx += 1;
        self.entered = false;
        self.acted = false;
        if self.idx >= self.steps.len() {
            let bad = self.results.iter().any(|r| r.status == Status::Fail);
            self.end(now, if bad { Outcome::Fail } else { Outcome::Pass });
        }
    }

    /// One tick: look at the drive, move the script on, and say what to do (if anything).
    pub fn tick(&mut self, o: &Obs, now: u64) -> Tick {
        if self.outcome.is_some() {
            return Tick::Idle;
        }
        let step = self.steps[self.idx].clone();
        if !self.entered {
            self.entered = true;
            self.step_started = now;
            let r = &mut self.results[self.idx];
            r.status = Status::Active;
            r.started = now;
            let t = step.text.clone();
            self.say(
                now,
                format!("step {}/{}: {t}", self.idx + 1, self.steps.len()),
            );
        }
        let waited = now.saturating_sub(self.step_started);
        let timed_out = step.timeout_s > 0 && waited > step.timeout_s;
        match &step.kind {
            Kind::Do(act) => {
                if !self.acted {
                    self.acted = true;
                    return Tick::Do(*act);
                }
                if o.busy.is_none() {
                    self.complete(now, true, String::new());
                } else if timed_out {
                    self.complete(
                        now,
                        false,
                        format!(
                            "still busy ({}) after {}s",
                            o.busy.clone().unwrap_or_default(),
                            step.timeout_s
                        ),
                    );
                }
            }
            Kind::Human(c) | Kind::Wait(c) => {
                if c.eval(o, self.step_started) {
                    self.complete(
                        now,
                        true,
                        if waited > 0 {
                            format!("{waited}s")
                        } else {
                            String::new()
                        },
                    );
                } else if timed_out {
                    let seen = if o.message.is_empty() {
                        o.state.clone()
                    } else {
                        format!("{}: {}", o.state, o.message)
                    };
                    self.complete(
                        now,
                        false,
                        format!(
                            "timed out after {}s waiting for {} (the drive was: {seen})",
                            step.timeout_s,
                            c.describe()
                        ),
                    );
                }
            }
            Kind::Expect(c) => {
                let ok = c.eval(o, 0);
                let seen = format!(
                    "state {}{}{}",
                    if o.state.is_empty() {
                        "unknown"
                    } else {
                        &o.state
                    },
                    if o.fstype.is_empty() {
                        String::new()
                    } else {
                        format!(", file system {}", o.fstype)
                    },
                    if o.message.is_empty() {
                        String::new()
                    } else {
                        format!(", \"{}\"", o.message)
                    }
                );
                self.complete(
                    now,
                    ok,
                    if ok {
                        String::new()
                    } else {
                        format!("wanted {}; saw {seen}", c.describe())
                    },
                );
            }
            Kind::Confirm(_) => {
                if self.confirmed.is_some() {
                    self.complete(now, true, "confirmed".into());
                } else if timed_out {
                    self.complete(
                        now,
                        false,
                        format!("no confirmation within {}s", step.timeout_s),
                    );
                }
            }
        }
        Tick::Idle
    }

    /// What the person should be told right now, if the script is waiting on them.
    pub fn prompt(&self) -> Option<String> {
        if self.outcome.is_some() {
            return None;
        }
        match self.steps.get(self.idx) {
            Some(s) if matches!(s.kind, Kind::Human(_) | Kind::Confirm(_)) && self.entered => {
                Some(s.text.clone())
            }
            _ => None,
        }
    }

    pub fn view(&self, now: u64) -> Value {
        let cur = self.steps.get(self.idx).filter(|_| self.outcome.is_none());
        json!({
            "case": self.case.id(),
            "title": self.case.title(),
            "drive": self.drive,
            "uuid": self.uuid,
            "outcome": self.outcome,
            "started": self.started,
            "finished": self.finished,
            "elapsed": self.finished.max(now).saturating_sub(self.started),
            "step": self.idx.min(self.steps.len().saturating_sub(1)) + 1,
            "of": self.steps.len(),
            "prompt": self.prompt(),
            "needs_confirm": cur.and_then(|s| if let Kind::Confirm(w) = &s.kind { Some(w.clone()) } else { None }),
            "waiting_for": cur.and_then(|s| match &s.kind { Kind::Human(c) | Kind::Wait(c) => Some(c.describe()), _ => None }),
            "steps": self.results,
            "log": self.log.iter().map(|(t, s)| json!({ "t": t, "msg": s })).collect::<Vec<_>>(),
        })
    }

    /// The plain-text report.
    pub fn report(&self, drive_line: &str, when: &str) -> String {
        let mut s = String::new();
        s.push_str(&format!("Drive test: {}\n", self.case.title()));
        s.push_str(&format!(
            "Drive: {} ({})\n{drive_line}\n",
            self.drive, self.uuid
        ));
        s.push_str(&format!(
            "When: {when}, {} s\n",
            self.finished.saturating_sub(self.started)
        ));
        let word = match self.outcome {
            Some(Outcome::Pass) => "PASS",
            Some(Outcome::Fail) => "FAIL",
            Some(Outcome::Inconclusive) => {
                "INCONCLUSIVE (the drive was not suitable for this case; nothing was proven)"
            }
            Some(Outcome::Aborted) => "ABORTED",
            None => "RUNNING",
        };
        s.push_str(&format!("Result: {word}\n\nSteps\n"));
        for (i, r) in self.results.iter().enumerate() {
            let mark = match r.status {
                Status::Pass => "ok  ",
                Status::Fail => "FAIL",
                Status::Note => "note",
                Status::Skipped => "skip",
                Status::Active => "...",
                Status::Pending => "    ",
            };
            s.push_str(&format!(
                "{:>2}. [{mark}] {}{}\n",
                i + 1,
                r.text,
                if r.note.is_empty() {
                    String::new()
                } else {
                    format!("\n         {}", r.note)
                }
            ));
        }
        s.push_str("\nLog\n");
        for (t, m) in &self.log {
            s.push_str(&format!("  +{:>4}s  {m}\n", t.saturating_sub(self.started)));
        }
        s.push_str("\nThis test never formats a drive and never writes a file to one.\n");
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obs(present: bool, state: &str) -> Obs {
        Obs {
            present,
            registered: true,
            state: state.into(),
            fstype: "exfat".into(),
            ..Default::default()
        }
    }

    /// Drive the script with a closure that plays the drive: given the tick's action and the
    /// clock, return the next observation.
    fn play(
        run: &mut Run,
        mut world: impl FnMut(Option<Act>, u64, &Run) -> Obs,
        max: u64,
    ) -> Vec<Act> {
        let mut acts = Vec::new();
        let mut o = world(None, 0, run);
        for t in 1..=max {
            match run.tick(&o, 1000 + t) {
                Tick::Do(a) => {
                    acts.push(a);
                    o = world(Some(a), t, run);
                }
                Tick::Idle => o = world(None, t, run),
            }
            if run.finished() {
                break;
            }
        }
        acts
    }

    #[test]
    fn protected_names_are_matched_loosely() {
        for n in ["5TB_01", "5tb_01", "5TB-01", "5TB 01", " 5tb01 "] {
            assert!(is_protected(&[n], &[]), "{n}");
        }
        assert!(is_protected(&["spare", "5TB_01"], &[]), "any of the names");
        assert!(!is_protected(&["music_1TB", "5TB_02", ""], &[]));
        assert!(
            is_protected(&["Backup1"], &["backup1".to_string()]),
            "extra list"
        );
        assert!(
            !is_protected(&["x"], &["".to_string()]),
            "an empty extra entry protects nothing"
        );
    }

    #[test]
    fn cases_parse_and_have_plans() {
        for c in Case::ALL {
            assert_eq!(Case::parse(c.id()), Some(c));
            assert!(!c.title().is_empty() && !c.needs().is_empty());
            let p = plan(c, "spare", true);
            assert!(p.len() >= 7, "{c:?}");
            assert!(
                matches!(p[0].kind, Kind::Human(Cond::Present(true))),
                "{c:?} starts by asking for the drive"
            );
        }
        assert_eq!(Case::parse("FAILED_CHECK"), Some(Case::FailedCheck));
        assert_eq!(Case::parse("fat"), None);
        assert!(Case::Ntfs.unregistered() && !Case::Exfat.unregistered());
    }

    #[test]
    fn no_plan_formats_or_repairs_without_a_typed_confirmation() {
        for c in Case::ALL {
            let p = plan(c, "spare", true);
            for (i, s) in p.iter().enumerate() {
                if s.kind == Kind::Do(Act::Repair) {
                    assert!(
                        matches!(p[i - 1].kind, Kind::Confirm(_)),
                        "{c:?}: repair needs the typed name just before it"
                    );
                }
            }
        }
        let acts: Vec<Act> = Case::ALL
            .iter()
            .flat_map(|c| plan(*c, "x", true))
            .filter_map(|s| {
                if let Kind::Do(a) = s.kind {
                    Some(a)
                } else {
                    None
                }
            })
            .collect();
        assert!(
            acts.iter().all(|a| matches!(
                a,
                Act::Attach | Act::Check | Act::Eject | Act::Repair | Act::Register | Act::Forget
            )),
            "the only actions are the drive manager's own"
        );
    }

    #[test]
    fn exfat_walkthrough_passes_when_the_drive_behaves() {
        let mut run = Run::new(Case::Exfat, "usb-exfat", "AAAA-BBBB", true, 1000);
        // a drive that is plugged in from the start, mounts, ejects, is unplugged at t=40, plugged at t=60
        let mut state = "idle".to_string();
        let mut busy_until = 0u64;
        let mut clean_at = 0u64;
        let acts = play(
            &mut run,
            |a, t, _| {
                match a {
                    Some(Act::Attach) => {
                        state = "online".into();
                        busy_until = t + 1;
                    }
                    Some(Act::Check) => {
                        clean_at = 1000 + t;
                        busy_until = t + 1;
                    }
                    Some(Act::Eject) => {
                        state = "ejected".into();
                        busy_until = t + 1;
                    }
                    _ => {}
                }
                let present = !(40..60).contains(&t);
                if t == 61 {
                    state = "online".into();
                }
                if t == 40 {
                    state = "removed".into();
                }
                Obs {
                    present,
                    registered: true,
                    state: state.clone(),
                    fstype: "exfat".into(),
                    busy: if t < busy_until {
                        Some("op".into())
                    } else {
                        None
                    },
                    check_clean: Some(true),
                    check_at: clean_at,
                    ..Default::default()
                }
            },
            400,
        );
        assert_eq!(
            run.outcome,
            Some(Outcome::Pass),
            "{}",
            run.report("", "now")
        );
        assert_eq!(acts, vec![Act::Attach, Act::Check, Act::Eject, Act::Check]);
        assert!(run.results.iter().all(|r| r.status == Status::Pass));
    }

    #[test]
    fn a_wrong_file_system_is_inconclusive_not_a_failure() {
        let mut run = Run::new(Case::Ext4, "x", "u", true, 1000);
        play(&mut run, |_, _, _| obs(true, "online"), 20); // exfat drive offered to the ext4 case
        assert_eq!(run.outcome, Some(Outcome::Inconclusive));
        assert!(run.results[1].note.contains("file system"));
        assert!(run
            .results
            .iter()
            .skip(2)
            .all(|r| r.status == Status::Skipped));
    }

    #[test]
    fn waiting_for_the_person_times_out_and_stops() {
        let mut run = Run::new(Case::Unplug, "x", "u", false, 1000);
        play(&mut run, |_, _, _| obs(false, "offline"), 400);
        assert_eq!(run.outcome, Some(Outcome::Fail));
        let r = &run.results[0];
        assert_eq!(r.status, Status::Fail);
        assert!(
            r.note.contains("timed out after 180s") && r.note.contains("plugged in"),
            "{}",
            r.note
        );
        assert!(run.prompt().is_none());
    }

    #[test]
    fn unplug_case_notes_a_dirty_drive_but_does_not_fail_it() {
        let mut run = Run::new(Case::Unplug, "spare", "u", true, 1000);
        let mut state = "idle".to_string();
        let mut busy_until = 0;
        let mut clean_at = 0;
        play(
            &mut run,
            |a, t, _| {
                match a {
                    Some(Act::Attach) => {
                        state = "online".into();
                        busy_until = t + 1;
                    }
                    Some(Act::Check) => {
                        clean_at = 1000 + t;
                        busy_until = t + 1;
                    }
                    _ => {}
                }
                if t == 30 {
                    state = "removed".into();
                }
                if t == 50 {
                    state = "online".into();
                }
                Obs {
                    present: !(30..50).contains(&t),
                    registered: true,
                    state: state.clone(),
                    fstype: "exfat".into(),
                    busy: if t < busy_until {
                        Some("x".into())
                    } else {
                        None
                    },
                    check_clean: Some(false),
                    check_at: clean_at,
                    ..Default::default()
                }
            },
            300,
        );
        assert_eq!(
            run.outcome,
            Some(Outcome::Pass),
            "{}",
            run.report("", "now")
        );
        let last = run.results.last().unwrap();
        assert_eq!(last.status, Status::Note);
        assert!(last.note.contains("wanted a check with no problems"));
    }

    #[test]
    fn unplug_case_fails_when_the_unit_never_notices() {
        let mut run = Run::new(Case::Unplug, "spare", "u", true, 1000);
        let mut busy_until = 0;
        play(
            &mut run,
            |a, t, _| {
                if a == Some(Act::Attach) {
                    busy_until = t + 1;
                }
                // unplugged at t=20 but the manager keeps saying "online"
                Obs {
                    present: !(20..=40).contains(&t),
                    registered: true,
                    state: "online".into(),
                    busy: if t < busy_until {
                        Some("x".into())
                    } else {
                        None
                    },
                    ..Default::default()
                }
            },
            300,
        );
        let removed = run.results.iter().find(|r| r.id == "removed").unwrap();
        assert_eq!(removed.status, Status::Fail);
        assert!(removed.note.contains("removed"), "{}", removed.note);
        assert_eq!(run.outcome, Some(Outcome::Fail));
    }

    #[test]
    fn failed_check_on_a_clean_drive_is_inconclusive() {
        let mut run = Run::new(Case::FailedCheck, "x", "u", true, 1000);
        let mut busy_until = 0;
        let mut clean_at = 0;
        play(
            &mut run,
            |a, t, _| {
                if a == Some(Act::Check) {
                    clean_at = 1000 + t;
                    busy_until = t + 1;
                }
                Obs {
                    present: true,
                    registered: true,
                    state: "online".into(),
                    busy: if t < busy_until {
                        Some("check".into())
                    } else {
                        None
                    },
                    check_clean: Some(true),
                    check_at: clean_at,
                    ..Default::default()
                }
            },
            100,
        );
        assert_eq!(run.outcome, Some(Outcome::Inconclusive));
        assert!(run.report("", "now").contains("not damaged"));
    }

    #[test]
    fn failed_check_expects_read_only_fallback_for_a_writable_drive() {
        let go = |writable: bool, end_state: &'static str, ro: bool| {
            let mut run = Run::new(Case::FailedCheck, "x", "u", writable, 1000);
            let mut state = "idle".to_string();
            let mut busy_until = 0;
            let mut clean_at = 0;
            play(
                &mut run,
                |a, t, _| {
                    match a {
                        Some(Act::Check) => {
                            clean_at = 1000 + t;
                            busy_until = t + 1;
                        }
                        Some(Act::Eject) => {
                            state = "ejected".into();
                            busy_until = t + 1;
                        }
                        Some(Act::Attach) => {
                            state = end_state.into();
                            busy_until = t + 1;
                        }
                        _ => {}
                    }
                    Obs {
                        present: true,
                        registered: true,
                        state: state.clone(),
                        busy: if t < busy_until {
                            Some("x".into())
                        } else {
                            None
                        },
                        check_clean: Some(false),
                        check_at: clean_at,
                        read_only: Some(ro),
                        ..Default::default()
                    }
                },
                400,
            );
            run
        };
        assert_eq!(
            go(true, "read-only-fallback", true).outcome,
            Some(Outcome::Pass)
        );
        assert_eq!(
            go(true, "online", false).outcome,
            Some(Outcome::Fail),
            "a damaged rw drive mounted online is a failure"
        );
        assert_eq!(go(false, "online", true).outcome, Some(Outcome::Pass));
    }

    #[test]
    fn repair_waits_for_the_typed_drive_name_and_nothing_else_counts() {
        let mut run = Run::new(Case::Repair, "spare-1", "u", true, 1000);
        let mut busy_until = 0;
        let mut clean_at = 0;
        let mut fixed = false;
        let mut now = 1000;
        let mut state = "online".to_string();
        let mut acts = Vec::new();
        for t in 1..=60u64 {
            now += 1;
            let o = Obs {
                present: true,
                registered: true,
                state: state.clone(),
                busy: if t < busy_until {
                    Some("x".into())
                } else {
                    None
                },
                check_clean: Some(fixed),
                check_at: clean_at,
                ..Default::default()
            };
            if let Tick::Do(a) = run.tick(&o, now) {
                acts.push(a);
                match a {
                    Act::Check => {
                        clean_at = now;
                        busy_until = t + 1;
                    }
                    Act::Repair => {
                        fixed = true;
                        busy_until = t + 1;
                        state = "online".into();
                    }
                    _ => {}
                }
            }
            if t == 30 {
                assert!(
                    run.prompt().unwrap().contains("spare-1"),
                    "the prompt names the drive"
                );
                assert!(
                    !acts.contains(&Act::Repair),
                    "no repair before the confirmation"
                );
                assert!(run.confirm("spare").is_err());
                assert!(run.confirm("").is_err());
                assert!(run.confirm("SPARE-1").is_err(), "case matters");
                assert!(!acts.contains(&Act::Repair));
                run.confirm(" spare-1 ").unwrap();
            }
            if run.finished() {
                break;
            }
        }
        assert_eq!(
            run.outcome,
            Some(Outcome::Pass),
            "{}",
            run.report("", "now")
        );
        assert_eq!(acts, vec![Act::Check, Act::Repair, Act::Check]);
        assert!(
            run.confirm("spare-1").is_err(),
            "nothing to confirm once finished"
        );
    }

    #[test]
    fn repair_without_a_confirmation_times_out_and_never_repairs() {
        let mut run = Run::new(Case::Repair, "spare-1", "u", true, 1000);
        let mut busy_until = 0;
        let mut clean_at = 0;
        let acts = play(
            &mut run,
            |a, t, _| {
                if a == Some(Act::Check) {
                    clean_at = 1000 + t;
                    busy_until = t + 1;
                }
                Obs {
                    present: true,
                    registered: true,
                    state: "online".into(),
                    busy: if t < busy_until {
                        Some("x".into())
                    } else {
                        None
                    },
                    check_clean: Some(false),
                    check_at: clean_at,
                    ..Default::default()
                }
            },
            600,
        );
        assert!(!acts.contains(&Act::Repair));
        assert_eq!(run.outcome, Some(Outcome::Fail));
        assert!(run
            .results
            .iter()
            .any(|r| r.id == "confirm" && r.note.contains("no confirmation")));
    }

    #[test]
    fn ntfs_must_be_refused_and_never_writable() {
        let go = |end_state: &'static str, ro: Option<bool>| {
            let mut run = Run::new(Case::Ntfs, "tmp", "u", false, 1000);
            let mut registered = false;
            let mut busy_until = 0;
            let acts = play(
                &mut run,
                |a, t, _| {
                    match a {
                        Some(Act::Register) => {
                            registered = true;
                            busy_until = t + 1;
                        }
                        Some(Act::Forget) => {
                            registered = false;
                            busy_until = t + 1;
                        }
                        _ => {}
                    }
                    Obs {
                        present: true,
                        registered,
                        state: if registered {
                            end_state.into()
                        } else {
                            String::new()
                        },
                        fstype: "ntfs".into(),
                        busy: if t < busy_until {
                            Some("x".into())
                        } else {
                            None
                        },
                        read_only: ro,
                        message: "cannot mount filesystem type 'ntfs'".into(),
                        ..Default::default()
                    }
                },
                100,
            );
            (run, acts)
        };
        let (run, acts) = go("error", None);
        assert_eq!(
            run.outcome,
            Some(Outcome::Pass),
            "{}",
            run.report("", "now")
        );
        assert_eq!(acts, vec![Act::Register, Act::Forget]);
        let (run, _) = go("online", Some(false));
        assert_eq!(
            run.outcome,
            Some(Outcome::Fail),
            "mounting NTFS writable is a failure"
        );
        let (run, _) = go("online", Some(true));
        assert_eq!(
            run.outcome,
            Some(Outcome::Fail),
            "this unit does not support NTFS, so mounting it at all is unexpected"
        );
    }

    #[test]
    fn abort_ends_the_run_and_skips_the_rest() {
        let mut run = Run::new(Case::Exfat, "x", "u", true, 1000);
        run.tick(&obs(false, "offline"), 1001);
        assert!(run.prompt().unwrap().contains("Plug in"));
        run.abort(1002, "stopped by the person");
        assert_eq!(run.outcome, Some(Outcome::Aborted));
        assert!(run.prompt().is_none());
        assert!(run
            .results
            .iter()
            .all(|r| matches!(r.status, Status::Skipped)));
        assert!(matches!(run.tick(&obs(true, "online"), 1003), Tick::Idle));
    }

    #[test]
    fn report_and_view_say_what_happened() {
        let mut run = Run::new(Case::Unplug, "x", "u", true, 1000);
        play(&mut run, |_, _, _| obs(false, "offline"), 400);
        let rep = run.report("exfat, 931 GB", "2026-12-08 17:00");
        assert!(
            rep.contains("Result: FAIL")
                && rep.contains("[FAIL] Plug in the drive")
                && rep.contains("never formats a drive"),
            "{rep}"
        );
        let v = run.view(2000);
        assert_eq!(v["outcome"], "fail");
        assert_eq!(v["case"], "unplug");
        assert_eq!(v["steps"].as_array().unwrap().len(), run.results.len());
    }
}
