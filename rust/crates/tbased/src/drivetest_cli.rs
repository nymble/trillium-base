// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! `trillium-base drivetest ...`: the in-person drive tests with prompts (docs/drivetest.md),
//! through the same API as Settings > Drives > Drive tests. `run` starts a test and then
//! follows it: it prints each instruction ("Unplug the drive now"), waits while the unit
//! detects what you did, prints each result and ends with the report. The exit status is 0
//! for a pass and 1 for anything else.

use std::io::{BufRead, Write};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

pub const USAGE: &str = "drivetest [list | run CASE DRIVE [--confirm DRIVE_NAME] | status | abort | reports | report [ID]] [--json]   (CASE = unplug | failed-check | repair | exfat | ext4 | ntfs)";

type Http = fn(&str, &str, Option<String>) -> Result<String, String>;

fn err_text(e: &str) -> String {
    let j = e.split_once(": ").map(|(_, j)| j).unwrap_or(e);
    serde_json::from_str::<Value>(j)
        .or_else(|_| serde_json::from_str::<Value>(e))
        .ok()
        .and_then(|v| v["error"].as_str().map(String::from))
        .unwrap_or_else(|| e.to_string())
}

fn get(http: Http, path: &str) -> Result<Value, String> {
    http("GET", path, None)
        .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
        .map_err(|e| err_text(&e))
}

fn post(http: Http, path: &str, body: Value) -> Result<Value, String> {
    http("POST", path, Some(body.to_string()))
        .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
        .map_err(|e| err_text(&e))
}

/// One line for a step that just finished, or None while it is pending or active.
pub fn step_line(s: &Value) -> Option<String> {
    let mark = match s["status"].as_str()? {
        "pass" => "ok  ",
        "fail" => "FAIL",
        "note" => "note",
        "skipped" => "skip",
        _ => return None,
    };
    let note = s["note"]
        .as_str()
        .filter(|n| !n.is_empty())
        .map(|n| format!("\n           {n}"))
        .unwrap_or_default();
    Some(format!(
        "  [{mark}] {}{note}",
        s["text"].as_str().unwrap_or("")
    ))
}

fn show_list(v: &Value, drives: &Value) {
    println!("Cases (trillium-base drivetest run CASE DRIVE):");
    for c in v["cases"].as_array().into_iter().flatten() {
        println!(
            "  {:<13} {}\n  {:<13} needs: {}",
            c["id"].as_str().unwrap_or(""),
            c["title"].as_str().unwrap_or(""),
            "",
            c["needs"].as_str().unwrap_or("")
        );
    }
    println!("\nRegistered drives:");
    for d in drives["drives"].as_array().into_iter().flatten() {
        println!(
            "  {:<14} {:<7} {:<3} {:<20} {}",
            d["name"].as_str().unwrap_or(""),
            d["fstype"].as_str().unwrap_or("not connected"),
            d["access"].as_str().unwrap_or(""),
            d["label"].as_str().unwrap_or(""),
            d["model"].as_str().unwrap_or("").trim()
        );
    }
    for n in drives["new"].as_array().into_iter().flatten() {
        println!(
            "  new (not registered): {} {} {}",
            n["label"].as_str().unwrap_or("(no label)"),
            n["uuid"].as_str().unwrap_or(""),
            n["fstype"].as_str().unwrap_or("")
        );
    }
    println!(
        "\nNever tested: {}. A test never formats a drive and never writes a file to one.",
        v["protected"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
}

fn show_run(r: &Value) {
    println!(
        "{} on {}: {}",
        r["title"].as_str().unwrap_or(""),
        r["drive"].as_str().unwrap_or(""),
        r["outcome"].as_str().unwrap_or("running")
    );
    for s in r["steps"].as_array().into_iter().flatten() {
        match step_line(s) {
            Some(l) => println!("{l}"),
            None if s["status"] == "active" => {
                println!("  [ >> ] {}", s["text"].as_str().unwrap_or(""))
            }
            None => {}
        }
    }
    if let Some(p) = r["prompt"].as_str() {
        println!("\n>>> {p}");
    }
}

fn read_line(input: &mut dyn BufRead) -> Option<String> {
    let mut l = String::new();
    match input.read_line(&mut l) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(l.trim().to_string()),
    }
}

/// Start a test and follow it to the end. `input` answers the questions.
pub fn follow(
    http: Http,
    case: &str,
    drive: &str,
    confirm: Option<String>,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
    poll: Duration,
) -> i32 {
    let before = get(http, "/storage/drivetest")
        .ok()
        .and_then(|v| v["reports"][0]["id"].as_str().map(String::from));
    let confirm = match confirm {
        Some(c) => c,
        None => {
            let _ = writeln!(out, "This test ejects and unplugs {drive} and stops anything playing from it. It never formats a drive and never writes a file to one.\nType the drive name ({drive}) to start: ");
            let _ = out.flush();
            match read_line(input) {
                Some(l) => l,
                None => {
                    let _ = writeln!(out, "drivetest: no confirmation, nothing was started.");
                    return 2;
                }
            }
        }
    };
    let mut cur = match post(
        http,
        "/storage/drivetest",
        json!({ "case": case, "drive": drive, "confirm": confirm }),
    ) {
        Ok(v) => v,
        Err(e) => {
            let _ = writeln!(out, "drivetest: {e}");
            return 2;
        }
    };
    let _ = writeln!(
        out,
        "\n{}  (step 1 of {})",
        cur["title"].as_str().unwrap_or(""),
        cur["of"]
    );
    let mut printed_steps = 0usize;
    let mut last_prompt = String::new();
    let mut bad_confirms = 0;
    let deadline = Instant::now() + Duration::from_secs(3 * 3600);
    loop {
        // new finished steps
        if let Some(steps) = cur["steps"].as_array() {
            while printed_steps < steps.len() {
                match step_line(&steps[printed_steps]) {
                    Some(l) => {
                        let _ = writeln!(out, "{l}");
                        printed_steps += 1;
                    }
                    None => break,
                }
            }
        }
        if cur["outcome"].is_string() {
            break;
        }
        if let Some(p) = cur["prompt"].as_str() {
            if p != last_prompt {
                last_prompt = p.to_string();
                let _ = writeln!(out, "\n>>> {p}");
                if let Some(w) = cur["waiting_for"].as_str() {
                    let _ = writeln!(out, "    (waiting for {w})");
                }
            }
            if cur["needs_confirm"].is_string() {
                let _ = write!(out, "    > ");
                let _ = out.flush();
                match read_line(input) {
                    Some(t) => match post(http, "/storage/drivetest/confirm", json!({ "text": t }))
                    {
                        Ok(v) => cur = v,
                        Err(e) => {
                            let _ = writeln!(out, "    {e}");
                            bad_confirms += 1;
                            if bad_confirms >= 3 {
                                let _ = post(http, "/storage/drivetest/abort", json!({}));
                            }
                        }
                    },
                    None => {
                        let _ = post(http, "/storage/drivetest/abort", json!({}));
                    }
                }
                std::thread::sleep(poll);
                match get(http, "/storage/drivetest") {
                    Ok(v) if v["run"].is_object() => cur = v["run"].clone(),
                    _ => {}
                }
                continue;
            }
        }
        if Instant::now() > deadline {
            let _ = writeln!(out, "drivetest: still running after 3 hours; stopping.");
            let _ = post(http, "/storage/drivetest/abort", json!({}));
        }
        std::thread::sleep(poll);
        match get(http, "/storage/drivetest") {
            Ok(v) if v["run"].is_object() => cur = v["run"].clone(),
            Ok(_) => {}
            Err(e) => {
                let _ = writeln!(out, "drivetest: {e}");
                return 1;
            }
        }
    }
    // the report is written just after the run ends
    let mut text = None;
    for _ in 0..40 {
        if let Ok(v) = get(http, "/storage/drivetest") {
            let id = v["reports"][0]["id"].as_str().map(String::from);
            if id.is_some() && id != before {
                if let Ok(r) = get(
                    http,
                    &format!("/storage/drivetest/reports/{}", id.unwrap_or_default()),
                ) {
                    text = Some((
                        r["text"].as_str().unwrap_or("").to_string(),
                        r["path"].as_str().unwrap_or("").to_string(),
                    ));
                    break;
                }
            }
        }
        std::thread::sleep(poll);
    }
    let _ = writeln!(out);
    match text {
        Some((t, path)) => {
            let _ = writeln!(out, "{t}\nReport saved on the unit: {path}");
        }
        None => {
            let _ = writeln!(
                out,
                "Result: {}",
                cur["outcome"].as_str().unwrap_or("unknown")
            );
        }
    }
    if cur["outcome"] == "pass" {
        0
    } else {
        1
    }
}

pub fn run(args: &[&str], http: Http) -> i32 {
    let json_out = args.contains(&"--json");
    let a: Vec<&str> = args.iter().copied().filter(|x| *x != "--json").collect();
    match a.as_slice() {
        [] | ["list"] => match (
            get(http, "/storage/drivetest"),
            get(http, "/storage/drives"),
        ) {
            (Ok(v), Ok(d)) => {
                if json_out {
                    println!("{}", json!({ "drivetest": v, "drives": d }));
                } else {
                    show_list(&v, &d);
                }
                0
            }
            (Err(e), _) | (_, Err(e)) => {
                eprintln!("drivetest: {e}");
                1
            }
        },
        ["status"] => match get(http, "/storage/drivetest") {
            Ok(v) => {
                if json_out {
                    println!("{v}");
                } else if v["run"].is_object() {
                    show_run(&v["run"]);
                } else {
                    println!("No drive test has run since the console started. Reports: trillium-base drivetest reports");
                }
                0
            }
            Err(e) => {
                eprintln!("drivetest: {e}");
                1
            }
        },
        ["abort"] => match post(http, "/storage/drivetest/abort", json!({})) {
            Ok(_) => {
                println!("Drive test stopped.");
                0
            }
            Err(e) => {
                eprintln!("drivetest: {e}");
                1
            }
        },
        ["reports"] => match get(http, "/storage/drivetest") {
            Ok(v) => {
                if json_out {
                    println!("{}", v["reports"]);
                } else {
                    for r in v["reports"].as_array().into_iter().flatten() {
                        println!(
                            "{:<60} {}",
                            r["id"].as_str().unwrap_or(""),
                            r["outcome"].as_str().unwrap_or("")
                        );
                    }
                }
                0
            }
            Err(e) => {
                eprintln!("drivetest: {e}");
                1
            }
        },
        ["report", rest @ ..] => {
            let id = match rest.first() {
                Some(id) => id.to_string(),
                None => match get(http, "/storage/drivetest")
                    .ok()
                    .and_then(|v| v["reports"][0]["id"].as_str().map(String::from))
                {
                    Some(i) => i,
                    None => {
                        eprintln!("drivetest: no reports yet");
                        return 1;
                    }
                },
            };
            match get(http, &format!("/storage/drivetest/reports/{id}")) {
                Ok(v) => {
                    if json_out {
                        println!("{v}");
                    } else {
                        println!(
                            "{}\nSaved on the unit: {}",
                            v["text"].as_str().unwrap_or(""),
                            v["path"].as_str().unwrap_or("")
                        );
                    }
                    0
                }
                Err(e) => {
                    eprintln!("drivetest: {e}");
                    1
                }
            }
        }
        ["run", case, drive, rest @ ..] => {
            let confirm = rest
                .iter()
                .position(|x| *x == "--confirm")
                .and_then(|i| rest.get(i + 1))
                .map(|s| s.to_string());
            let stdin = std::io::stdin();
            let mut lock = stdin.lock();
            follow(
                http,
                case,
                drive,
                confirm,
                &mut lock,
                &mut std::io::stdout(),
                Duration::from_millis(700),
            )
        }
        _ => {
            eprintln!("usage: trillium-base {USAGE}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn step_lines() {
        assert_eq!(
            step_line(&json!({"status": "pass", "text": "Attach", "note": ""})).unwrap(),
            "  [ok  ] Attach"
        );
        assert!(
            step_line(&json!({"status": "fail", "text": "Check", "note": "timed out"}))
                .unwrap()
                .contains("[FAIL] Check\n           timed out")
        );
        assert!(
            step_line(&json!({"status": "note", "text": "x", "note": ""}))
                .unwrap()
                .contains("[note]")
        );
        assert!(step_line(&json!({"status": "pending", "text": "x"})).is_none());
        assert!(step_line(&json!({"status": "active", "text": "x"})).is_none());
    }

    #[test]
    fn err_text_unwraps() {
        assert_eq!(err_text("HTTP 400: {\"error\":\"nope\"}"), "nope");
        assert_eq!(err_text("{\"error\":\"x\"}"), "x");
        assert_eq!(err_text("plain"), "plain");
    }

    // A scripted unit: each GET /storage/drivetest pops the next state.
    static SCRIPT: Mutex<Vec<Value>> = Mutex::new(Vec::new());
    static POSTS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    /// The scripted unit is shared, so the tests that use it run one at a time.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    fn fake(method: &str, path: &str, body: Option<String>) -> Result<String, String> {
        if method == "POST" {
            POSTS
                .lock()
                .unwrap()
                .push((path.to_string(), body.clone().unwrap_or_default()));
            let s = SCRIPT.lock().unwrap();
            if path == "/storage/drivetest/confirm" {
                let b: Value = serde_json::from_str(&body.unwrap()).unwrap();
                return if b["text"] == "spare" {
                    Ok(s.first().cloned().unwrap_or_default().to_string())
                } else {
                    Err("{\"error\":\"Type the drive name exactly (spare)\"}".into())
                };
            }
            if path == "/storage/drivetest" {
                return Ok(s.first().cloned().unwrap_or_default().to_string());
            }
            return Ok("{}".into());
        }
        if path == "/storage/drivetest" {
            if POSTS.lock().unwrap().is_empty() {
                return Ok(json!({"run": null, "reports": []}).to_string()); // before the test starts
            }
            let mut s = SCRIPT.lock().unwrap();
            let cur = if s.len() > 1 {
                s.remove(0)
            } else {
                s[0].clone()
            };
            let reports = if cur["outcome"].is_string() {
                json!([{"id": "r1"}])
            } else {
                json!([])
            };
            return Ok(json!({"run": cur, "reports": reports}).to_string());
        }
        if path == "/storage/drivetest/reports/r1" {
            return Ok(json!({"text": "Result: PASS\n", "path": "/tmp/r1.txt"}).to_string());
        }
        Err("unexpected".into())
    }

    fn run_state(
        prompt: Option<&str>,
        confirm: Option<&str>,
        steps: Vec<(&str, &str)>,
        outcome: Option<&str>,
    ) -> Value {
        json!({
            "title": "Unplug without Eject", "drive": "spare", "of": 3, "prompt": prompt, "needs_confirm": confirm, "waiting_for": prompt.map(|_| "the drive to be unplugged"),
            "outcome": outcome,
            "steps": steps.into_iter().map(|(t, s)| json!({"text": t, "status": s, "note": ""})).collect::<Vec<_>>(),
        })
    }

    #[test]
    fn follow_prints_prompts_steps_and_the_report_and_exits_by_outcome() {
        let _g = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        *SCRIPT.lock().unwrap() = vec![
            run_state(
                Some("Pull the cable out now WITHOUT pressing Eject."),
                None,
                vec![("Attach", "pass"), ("Pull", "active"), ("Done", "pending")],
                None,
            ),
            run_state(
                None,
                None,
                vec![("Attach", "pass"), ("Pull", "pass"), ("Done", "active")],
                None,
            ),
            run_state(
                None,
                None,
                vec![("Attach", "pass"), ("Pull", "pass"), ("Done", "pass")],
                Some("pass"),
            ),
        ];
        POSTS.lock().unwrap().clear();
        let mut out = Vec::new();
        let code = follow(
            fake,
            "unplug",
            "spare",
            Some("spare".into()),
            &mut "".as_bytes(),
            &mut out,
            Duration::from_millis(1),
        );
        let out = String::from_utf8(out).unwrap();
        assert_eq!(code, 0, "{out}");
        assert!(
            out.contains(">>> Pull the cable out now WITHOUT pressing Eject."),
            "{out}"
        );
        assert!(
            out.contains("(waiting for the drive to be unplugged)"),
            "{out}"
        );
        assert!(
            out.contains("[ok  ] Pull")
                && out.contains("Result: PASS")
                && out.contains("/tmp/r1.txt"),
            "{out}"
        );
        let posts = POSTS.lock().unwrap();
        assert_eq!(posts[0].0, "/storage/drivetest");
        assert!(
            posts[0].1.contains("\"confirm\":\"spare\"")
                && posts[0].1.contains("\"case\":\"unplug\"")
        );
    }

    #[test]
    fn follow_asks_for_the_drive_name_before_starting_and_stops_without_it() {
        let _g = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        *SCRIPT.lock().unwrap() = vec![run_state(None, None, vec![], Some("pass"))];
        POSTS.lock().unwrap().clear();
        let mut out = Vec::new();
        let code = follow(
            fake,
            "unplug",
            "spare",
            None,
            &mut "".as_bytes(),
            &mut out,
            Duration::from_millis(1),
        );
        assert_eq!(code, 2);
        assert!(
            POSTS.lock().unwrap().is_empty(),
            "nothing is started without the typed name"
        );
        assert!(String::from_utf8(out)
            .unwrap()
            .contains("Type the drive name (spare)"));
    }

    #[test]
    fn follow_reads_a_confirmation_and_retries_a_wrong_one() {
        let _g = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        *SCRIPT.lock().unwrap() = vec![
            run_state(
                Some("Repair rewrites ... Type the drive name (spare) to go ahead."),
                Some("spare"),
                vec![("Check", "pass"), ("Confirm", "active")],
                None,
            ),
            run_state(
                None,
                None,
                vec![("Check", "pass"), ("Confirm", "pass")],
                Some("pass"),
            ),
        ];
        POSTS.lock().unwrap().clear();
        let mut out = Vec::new();
        let code = follow(
            fake,
            "repair",
            "spare",
            Some("spare".into()),
            &mut "wrong\nspare\n".as_bytes(),
            &mut out,
            Duration::from_millis(1),
        );
        let out = String::from_utf8(out).unwrap();
        assert_eq!(code, 0, "{out}");
        assert!(
            out.contains("Type the drive name exactly (spare)"),
            "the wrong answer is explained: {out}"
        );
        let confirms = POSTS
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p.0.ends_with("/confirm"))
            .count();
        assert_eq!(confirms, 2);
    }

    #[test]
    fn a_failed_test_exits_one() {
        let _g = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        *SCRIPT.lock().unwrap() = vec![run_state(None, None, vec![("Pull", "fail")], Some("fail"))];
        let mut out = Vec::new();
        assert_eq!(
            follow(
                fake,
                "unplug",
                "spare",
                Some("spare".into()),
                &mut "".as_bytes(),
                &mut out,
                Duration::from_millis(1)
            ),
            1
        );
    }
}
