// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Drive tests with human prompts (docs/drivetest.md): the runner. The script itself, with its
//! cases and safety rules, is `tbase_core::drivetest`; this module starts a run, feeds it
//! what the drive manager reports twice a second, carries out the actions it asks for with the
//! drive manager's own operations (attach, read-only check, eject, repair, register read-only,
//! forget), and writes the report. It never formats a drive and never writes a file to one.
//! Drives named in `tbase_core::drivetest::PROTECTED` (5TB_01) are refused for every case.

use axum::extract::Path as UrlPath;

use super::*;
use tbase_core::drivetest::{self as dt, Act, Case, Obs as DObs, Outcome, Run, Tick};

/// One run at a time; the last finished run stays until the next one starts.
static RUN: Mutex<Option<Run>> = Mutex::new(None);

const TEMP_NAME: &str = "drivetest-ntfs";

fn extra_protected() -> Vec<String> {
    std::env::var("TBASE_DRIVETEST_PROTECT")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn secs() -> u64 {
    crate::timefmt::now_secs().max(0) as u64
}

fn err(code: StatusCode, e: impl ToString) -> (StatusCode, Json<Value>) {
    (code, Json(json!({ "error": e.to_string() })))
}

/// What the drive manager says about `uuid` right now (registered or a new drive).
fn observe(m: &Mgr, uuid: &str) -> DObs {
    let v = status_json(m);
    if let Some(d) = v["drives"].as_array().into_iter().flatten().find(|d| {
        d["uuid"]
            .as_str()
            .is_some_and(|u| u.eq_ignore_ascii_case(uuid))
    }) {
        let state = d["state"].as_str().unwrap_or("").to_string();
        return DObs {
            present: d["connected"] == true,
            registered: true,
            state,
            busy: d["busy"].as_str().map(String::from),
            fstype: d["fstype"].as_str().unwrap_or("").to_string(),
            check_clean: d["check"]["clean"].as_bool(),
            check_at: d["check"]["at"].as_u64().unwrap_or(0),
            message: d["message"].as_str().unwrap_or("").to_string(),
            read_only: if d["mounted_at"].as_str().is_some_and(|x| !x.is_empty()) {
                d["read_only"].as_bool()
            } else {
                None
            },
        };
    }
    if let Some(n) = v["new"].as_array().into_iter().flatten().find(|d| {
        d["uuid"]
            .as_str()
            .is_some_and(|u| u.eq_ignore_ascii_case(uuid))
    }) {
        return DObs {
            present: true,
            registered: false,
            fstype: n["fstype"].as_str().unwrap_or("").to_string(),
            read_only: if n["mounted_at"].as_str().is_some_and(|x| !x.is_empty()) {
                n["read_only"].as_bool()
            } else {
                None
            },
            ..Default::default()
        };
    }
    DObs::default()
}

/// Carry out one action of the script. Returns an error text when it could not be started.
fn act(m: &Arc<Mgr>, a: Act, uuid: &str) -> Result<(), String> {
    match a {
        Act::Attach => {
            if m.seen(uuid).is_none() {
                return Err("the drive is not connected".into());
            }
            m.spawn_op(uuid, "attach", |m, c| m.attach(c));
        }
        Act::Check => m.spawn_op(uuid, "check", |m, c| m.check(c)),
        Act::Eject => m.spawn_op(uuid, "eject", |m, c| m.eject(c, false)),
        Act::Repair => m.spawn_op(uuid, "repair", |m, c| m.repair(c)),
        Act::Forget => m.spawn_op(uuid, "forget", forget_op),
        Act::Register => {
            let s = m.seen(uuid).ok_or("the drive is not connected")?;
            if dt::is_protected(&[&s.label, TEMP_NAME], &extra_protected()) {
                return Err("protected drive".into());
            }
            if m.reg.lock().unwrap().by_name(TEMP_NAME).is_some() {
                return Err(format!("a drive named {TEMP_NAME} is already registered"));
            }
            // Always read-only, never the library role: this registration exists only for the test.
            let d = DriveCfg {
                uuid: s.uuid.clone(),
                name: TEMP_NAME.into(),
                role: "staging".into(),
                access: "ro".into(),
                mount: String::new(),
                auto: true,
            };
            m.reg.lock().unwrap().upsert(d.clone())?;
            m.save()?;
            m.app.event(
                "info",
                format!(
                    "drive test: {} registered read-only as {TEMP_NAME}",
                    s.label
                ),
            );
            if s.mountpoint.is_empty() {
                m.spawn_op(&d.uuid, "attach", |m, c| m.attach(c));
            } else {
                m.set(
                    &d.uuid,
                    State::Foreign,
                    format!("Mounted by the system at {}.", s.mountpoint),
                );
            }
        }
    }
    Ok(())
}

fn reports_dir(m: &Mgr) -> PathBuf {
    m.app.paths.drivetests()
}

/// Describe the drive for the report header.
fn drive_line(m: &Mgr, uuid: &str) -> String {
    let v = status_json(m);
    let d = v["drives"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(v["new"].as_array().into_iter().flatten())
        .find(|d| {
            d["uuid"]
                .as_str()
                .is_some_and(|u| u.eq_ignore_ascii_case(uuid))
        })
        .cloned()
        .unwrap_or_default();
    let gb = d["size"]
        .as_u64()
        .map(|b| format!("{:.1} GB", b as f64 / 1e9))
        .unwrap_or_else(|| "size unknown".into());
    format!(
        "Model: {}; file system: {}; label: {}; size: {}; access: {}",
        d["model"].as_str().unwrap_or("unknown").trim(),
        d["fstype"].as_str().unwrap_or("unknown"),
        d["label_fs"].as_str().or(d["label"].as_str()).unwrap_or(""),
        gb,
        d["access"].as_str().unwrap_or("not registered"),
    )
}

fn safe_name(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Write the report files and return their id.
fn write_report(m: &Mgr, run: &Run, line: &str) -> Option<String> {
    let t = crate::timefmt::now_secs();
    let id = format!(
        "{}-{}-{}",
        crate::timefmt::stamp(t),
        run.case.id(),
        safe_name(&run.drive)
    );
    let dir = reports_dir(m);
    std::fs::create_dir_all(&dir).ok()?;
    let when = crate::timefmt::iso_local(t);
    let text = run.report(line, &when);
    let mut j = run.view(secs());
    j["drive_line"] = json!(line);
    j["report"] = json!(text);
    crate::paths::write_atomic(&dir.join(format!("{id}.txt")), text.as_bytes()).ok()?;
    crate::paths::write_atomic(
        &dir.join(format!("{id}.json")),
        serde_json::to_string_pretty(&j).ok()?.as_bytes(),
    )
    .ok()?;
    Some(id)
}

fn runner(m: Arc<Mgr>, uuid: String) {
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let o = observe(&m, &uuid);
        let now = secs();
        let (tick, finished) = {
            let mut g = RUN.lock().unwrap();
            let Some(run) = g.as_mut() else { return };
            if run.finished() {
                return;
            }
            let t = run.tick(&o, now);
            (t, run.finished())
        };
        if let Tick::Do(a) = tick {
            if let Err(e) = act(&m, a, &uuid) {
                let mut g = RUN.lock().unwrap();
                if let Some(run) = g.as_mut() {
                    run.abort(secs(), &format!("could not {}: {e}", a.name()));
                }
                break;
            }
        }
        if finished {
            break;
        }
    }
    // finished or aborted: write the report
    let (run, line) = {
        let g = RUN.lock().unwrap();
        match g.as_ref() {
            Some(r) => (r.clone(), drive_line(&m, &uuid)),
            None => return,
        }
    };
    let id = write_report(&m, &run, &line);
    let outcome = serde_json::to_value(run.outcome)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default();
    m.app.event(
        if run.outcome == Some(Outcome::Pass) {
            "info"
        } else {
            "warn"
        },
        format!(
            "drive test {} on {}: {outcome}{}",
            run.case.id(),
            run.drive,
            id.map(|i| format!(" (report {i})")).unwrap_or_default()
        ),
    );
}

fn recent_reports(m: &Mgr) -> Vec<Value> {
    let mut v: Vec<(String, Value)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(reports_dir(m)) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if let Some(id) = n.strip_suffix(".json") {
                let j: Value = std::fs::read_to_string(e.path())
                    .ok()
                    .and_then(|t| serde_json::from_str(&t).ok())
                    .unwrap_or_default();
                v.push((id.to_string(), json!({ "id": id, "case": j["case"], "drive": j["drive"], "outcome": j["outcome"] })));
            }
        }
    }
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().take(10).map(|x| x.1).collect()
}

async fn get_state() -> super::R {
    let m = mgr()?;
    let run = RUN.lock().unwrap().as_ref().map(|r| r.view(secs()));
    let cases: Vec<Value> = Case::ALL.iter().map(|c| json!({ "id": c.id(), "title": c.title(), "needs": c.needs(), "unregistered": c.unregistered(), "fs": c.fs() })).collect();
    Ok(Json(
        json!({ "cases": cases, "run": run, "reports": recent_reports(&m), "protected": dt::PROTECTED }),
    ))
}

#[derive(Deserialize)]
struct StartBody {
    case: String,
    drive: String,
    #[serde(default)]
    confirm: String,
}

async fn start_run(Json(b): Json<StartBody>) -> super::R {
    let m = mgr()?;
    let case = Case::parse(&b.case).ok_or_else(|| {
        err(
            StatusCode::BAD_REQUEST,
            format!(
                "unknown case {:?}; one of: {}",
                b.case,
                Case::ALL
                    .iter()
                    .map(|c| c.id())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )
    })?;
    {
        let g = RUN.lock().unwrap();
        if g.as_ref().is_some_and(|r| !r.finished()) {
            return Err(err(
                StatusCode::CONFLICT,
                "A drive test is already running. Abort it or wait for it to finish.",
            ));
        }
    }
    let extra = extra_protected();
    // Find the drive: registered by name or uuid, or (NTFS) a plugged-in drive that is not registered.
    let (uuid, name, writable, shown) = if case.unregistered() {
        let seen = m.seen.lock().unwrap().clone();
        let reg = m.reg.lock().unwrap().clone();
        let s = seen.iter().find(|s| s.uuid.eq_ignore_ascii_case(&b.drive) || (!s.label.is_empty() && s.label.eq_ignore_ascii_case(&b.drive))).cloned().ok_or_else(|| err(StatusCode::BAD_REQUEST, "That drive is not plugged in. Plug the NTFS drive in first, then name it by its label or UUID."))?;
        if dt::is_protected(&[&s.label, &b.drive], &extra) {
            return Err(err(
                StatusCode::FORBIDDEN,
                format!("{} is protected: drive tests never touch it.", s.label),
            ));
        }
        if reg.get(&s.uuid).is_some() {
            return Err(err(StatusCode::BAD_REQUEST, "That drive is already registered. The NTFS case needs a drive that is not registered."));
        }
        let shown = if s.label.is_empty() {
            s.uuid.clone()
        } else {
            s.label.clone()
        };
        (s.uuid.clone(), shown, false, s.label.clone())
    } else {
        let cfg = m.cfg(&b.drive).map_err(|e| err(StatusCode::BAD_REQUEST, format!("{e}. Register the drive first (Settings > Drives, or trillium-base storage add).")))?;
        let label = m.seen(&cfg.uuid).map(|s| s.label).unwrap_or_default();
        if dt::is_protected(&[&cfg.name, &label, &b.drive], &extra) {
            return Err(err(
                StatusCode::FORBIDDEN,
                format!("{} is protected: drive tests never touch it.", cfg.name),
            ));
        }
        if m.rt
            .lock()
            .unwrap()
            .get(&cfg.uuid)
            .is_some_and(|r| r.busy.is_some())
        {
            return Err(err(
                StatusCode::CONFLICT,
                "The drive is busy. Try again when it finishes.",
            ));
        }
        (cfg.uuid.clone(), cfg.name.clone(), cfg.writable(), label)
    };
    let _ = shown;
    if b.confirm.trim() != name {
        return Err(err(StatusCode::BAD_REQUEST, format!("To start, repeat the drive name in confirm: {name:?}. This test ejects and unplugs the drive and stops anything playing from it.")));
    }
    let run = Run::new(case, &name, &uuid, writable, secs());
    let view = run.view(secs());
    *RUN.lock().unwrap() = Some(run);
    m.app.event(
        "info",
        format!("drive test {} started on {name}", case.id()),
    );
    let mm = m.clone();
    std::thread::Builder::new()
        .name("drivetest".into())
        .spawn(move || runner(mm, uuid))
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(view))
}

#[derive(Deserialize)]
struct ConfirmBody {
    #[serde(default)]
    text: String,
}

async fn confirm(Json(b): Json<ConfirmBody>) -> super::R {
    let mut g = RUN.lock().unwrap();
    let run = g
        .as_mut()
        .ok_or_else(|| err(StatusCode::CONFLICT, "No drive test is running."))?;
    run.confirm(&b.text)
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Json(run.view(secs())))
}

/// Whether a drive test is running (started and not yet finished).
pub(crate) fn is_running() -> bool {
    RUN.lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|r| !r.finished())
}

/// Recovery soft reset: stop a running drive test the same way the Abort button does.
/// Idle or finished is not an error here; the result says what was found.
pub fn abort_running(reason: &str) -> Value {
    let mut g = RUN.lock().unwrap();
    match g.as_mut() {
        None => json!({ "running": false }),
        Some(run) if run.finished() => {
            json!({ "running": false, "note": "the last drive test already finished" })
        }
        Some(run) => {
            run.abort(secs(), reason);
            json!({ "running": true, "aborted": true })
        }
    }
}

async fn abort() -> super::R {
    let mut g = RUN.lock().unwrap();
    let run = g
        .as_mut()
        .ok_or_else(|| err(StatusCode::CONFLICT, "No drive test is running."))?;
    if run.finished() {
        return Err(err(
            StatusCode::CONFLICT,
            "The drive test already finished.",
        ));
    }
    run.abort(secs(), "stopped by you");
    Ok(Json(run.view(secs())))
}

async fn report(UrlPath(id): UrlPath<String>) -> super::R {
    let m = mgr()?;
    if id.is_empty()
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '_')
        || id.contains("..")
    {
        return Err(err(StatusCode::BAD_REQUEST, "bad report id"));
    }
    let dir = reports_dir(&m);
    let text = std::fs::read_to_string(dir.join(format!("{id}.txt")))
        .map_err(|_| err(StatusCode::NOT_FOUND, "no such report"))?;
    let j: Value = std::fs::read_to_string(dir.join(format!("{id}.json")))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    Ok(Json(
        json!({ "id": id, "text": text, "json": j, "path": dir.join(format!("{id}.txt")).display().to_string() }),
    ))
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/storage/drivetest", get(get_state).post(start_run))
        .route("/storage/drivetest/confirm", post(confirm))
        .route("/storage/drivetest/abort", post(abort))
        .route("/storage/drivetest/reports/{id}", get(report))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_names_are_safe() {
        assert_eq!(safe_name("5 TB/../x"), "5_TB_.._x");
        assert_eq!(safe_name("usb-1.a"), "usb-1.a");
    }

    #[test]
    fn protected_list_comes_from_the_environment_too() {
        std::env::remove_var("TBASE_DRIVETEST_PROTECT");
        assert!(extra_protected().is_empty());
        std::env::set_var("TBASE_DRIVETEST_PROTECT", " Backup1, ,x ");
        assert_eq!(
            extra_protected(),
            vec!["Backup1".to_string(), "x".to_string()]
        );
        std::env::remove_var("TBASE_DRIVETEST_PROTECT");
    }

    #[test]
    fn the_runner_never_calls_a_format_or_write_helper() {
        // The helper verbs this module may use; "format", "mkfs", "wipefs" and writes are not among them.
        let src = include_str!("drivetest.rs");
        let body = src.split("#[cfg(test)]").next().unwrap();
        for bad in [
            "mkfs",
            "wipefs",
            "\"format\"",
            "std::fs::write(",
            "File::create",
            "dd if=",
        ] {
            assert!(!body.contains(bad), "the runner must not contain {bad}");
        }
        for ok in ["spawn_op", "forget_op"] {
            assert!(body.contains(ok));
        }
    }
}
