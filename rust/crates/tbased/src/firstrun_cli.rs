// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! `trillium-base firstrun ...`: the first-start questions from the command line, through the
//! same API as the console's welcome card (docs/first-run.md). `ask` goes through the five
//! network features one by one, each pre-answered with today's default (press Enter to keep it);
//! `answer` takes every answer as a flag.

use std::io::{BufRead, Write};

use serde_json::{json, Map, Value};

pub const USAGE: &str = "firstrun [status | ask | answer [--defaults] [--radio-art A] [--artwork-lookup A] [--radio-directory A] [--firmware-release A] [--web-links A]] [--json]   (A = allow | not-now)";

type Http = fn(&str, &str, Option<String>) -> Result<String, String>;

const FLAGS: [(&str, &str); 5] = [
    ("--radio-art", "radio_art"),
    ("--artwork-lookup", "artwork_lookup"),
    ("--radio-directory", "radio_directory"),
    ("--firmware-release", "firmware_release"),
    ("--web-links", "web_links"),
];

fn yn(v: &Value) -> &'static str {
    if v.as_bool() == Some(true) {
        "on"
    } else {
        "off"
    }
}

fn show(v: &Value) {
    if v["done"] == true {
        match v["how"].as_str() {
            Some("migrated") => println!(
                "First start: not asked (this unit was already set up; its settings were kept)."
            ),
            _ => println!(
                "First start: answered{}.",
                v["at"]
                    .as_str()
                    .filter(|a| !a.is_empty())
                    .map(|a| format!(" at {a}"))
                    .unwrap_or_default()
            ),
        }
    } else {
        println!("First start: not answered yet. Cover art, artwork lookup, the station directory, update checks and website links\nstay off until you answer (open the console, or: trillium-base firstrun ask).");
    }
    let c = &v["current"];
    println!("  radio cover art          {}", yn(&c["radio_art"]));
    println!("  artwork lookup           {}", yn(&c["artwork_lookup"]));
    println!("  station directory        {}", yn(&c["radio_directory"]));
    println!("  firmware release check   {}", yn(&c["firmware_release"]));
    println!("  website links            {}", yn(&c["web_links"]));
    println!(
        "  update check mode        {}",
        c["updates_mode"].as_str().unwrap_or("off")
    );
}

fn norm(v: &str) -> String {
    v.replace('-', "_")
}

/// Build the POST body from `answer` flags, or say what is wrong with the arguments. Without
/// `--defaults` every answer must be given; with it, today's defaults fill the gaps (a flag
/// still overrides them).
pub fn body(args: &[&str], defaults: &Value) -> Result<Value, String> {
    let mut given: Map<String, Value> = Map::new();
    let mut use_defaults = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match *a {
            "--defaults" => use_defaults = true,
            "--json" => {}
            // the beta.4 name for the update question
            "--updates" => {
                let v = it.next().ok_or("--updates needs allow or not-now")?;
                given.insert("firmware_release".into(), json!(norm(v)));
            }
            other => match FLAGS.iter().find(|(f, _)| *f == other) {
                Some((f, id)) => {
                    let v = it
                        .next()
                        .ok_or_else(|| format!("{f} needs allow or not-now"))?;
                    given.insert((*id).into(), json!(norm(v)));
                }
                None => return Err(format!("unknown argument {other:?}")),
            },
        }
    }
    let mut out = Map::new();
    for (f, id) in FLAGS {
        if let Some(v) = given.get(id) {
            out.insert(id.into(), v.clone());
        } else if use_defaults {
            let d = defaults
                .get(id)
                .cloned()
                .ok_or_else(|| format!("the unit gave no default for {id}"))?;
            out.insert(id.into(), d);
        } else {
            return Err(format!("answer every question: {f} is missing (or add --defaults to accept today's defaults for the rest, or use: trillium-base firstrun ask)"));
        }
    }
    Ok(Value::Object(out))
}

/// The unit's defaults as `{id: "allow"|"not_now"}`, from a `GET /firstrun` reply.
fn defaults_of(v: &Value) -> Value {
    let mut m = Map::new();
    for q in v["questions"].as_array().into_iter().flatten() {
        if let (Some(id), Some(d)) = (q["id"].as_str(), q["default"].as_str()) {
            m.insert(id.into(), json!(d));
        }
    }
    Value::Object(m)
}

/// Ask the questions one at a time. Enter keeps the pre-selected default; y/yes/allow and
/// n/no/not-now answer. Returns the POST body. End of input before the last answer is an error,
/// so nothing is saved by accident.
pub fn ask(state: &Value, input: &mut dyn BufRead, out: &mut dyn Write) -> Result<Value, String> {
    let qs = state["questions"]
        .as_array()
        .ok_or("the unit sent no questions")?;
    let _ = writeln!(out, "Welcome to Trillium Base. It works fully offline and asks before it uses the internet.\nFor each feature: y = allow, n = not now, Enter = the pre-selected answer. You can change any of them later in Settings.\n");
    let mut body = Map::new();
    for (i, q) in qs.iter().enumerate() {
        let id = q["id"].as_str().ok_or("a question has no id")?;
        let def_on = q["default"].as_str() == Some("allow");
        loop {
            let _ = writeln!(
                out,
                "{}/{}  {}\n     {}",
                i + 1,
                qs.len(),
                q["text"].as_str().unwrap_or(id),
                q["why"].as_str().unwrap_or("")
            );
            let _ = write!(out, "     Allow? [{}] ", if def_on { "Y/n" } else { "y/N" });
            let _ = out.flush();
            let mut line = String::new();
            let n = input
                .read_line(&mut line)
                .map_err(|e| format!("could not read the answer: {e}"))?;
            if n == 0 {
                return Err(format!("no answer for {id}: nothing was saved"));
            }
            let a = match line.trim().to_ascii_lowercase().as_str() {
                "" => Some(def_on),
                "y" | "yes" | "allow" => Some(true),
                "n" | "no" | "not-now" | "not_now" | "notnow" => Some(false),
                _ => None,
            };
            match a {
                Some(on) => {
                    body.insert(id.into(), json!(if on { "allow" } else { "not_now" }));
                    let _ = writeln!(out);
                    break;
                }
                None => {
                    let _ = writeln!(
                        out,
                        "     Please answer y or n (or press Enter for the default)."
                    );
                }
            }
        }
    }
    Ok(Value::Object(body))
}

fn err_text(e: &str) -> String {
    serde_json::from_str::<Value>(e)
        .ok()
        .and_then(|v| v["error"].as_str().map(String::from))
        .unwrap_or_else(|| e.to_string())
}

pub fn run(args: &[&str], http: Http) -> i32 {
    let json_out = args.contains(&"--json");
    let (cmd, rest) = match args.split_first() {
        Some((c, r)) if !c.starts_with("--") => (*c, r),
        _ => ("status", args),
    };
    let res = match cmd {
        "status" => http("GET", "/firstrun", None),
        "ask" | "answer" => {
            let state = match http("GET", "/firstrun", None)
                .and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string()))
            {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("firstrun: {}", err_text(&e));
                    return 1;
                }
            };
            if state["done"] == true {
                eprintln!("firstrun: the first-start questions are already answered (or this unit was already set up). Change them in Settings.");
                return 1;
            }
            let b = if cmd == "ask" {
                let stdin = std::io::stdin();
                let mut lock = stdin.lock();
                ask(&state, &mut lock, &mut std::io::stdout())
            } else {
                body(rest, &defaults_of(&state))
            };
            match b {
                Ok(b) => http("POST", "/firstrun", Some(b.to_string())),
                Err(e) => {
                    eprintln!("firstrun: {e}");
                    return 2;
                }
            }
        }
        other => {
            eprintln!("firstrun: unknown command {other:?}; usage: {USAGE}");
            return 2;
        }
    };
    match res {
        Ok(t) => {
            if json_out {
                println!("{t}");
            } else if let Ok(v) = serde_json::from_str::<Value>(&t) {
                show(&v);
            }
            0
        }
        Err(e) => {
            eprintln!("firstrun: {}", err_text(&e));
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> Value {
        let q = |id: &str, def: &str| json!({"id": id, "text": format!("Question {id}?"), "why": "why", "default": def});
        json!({"done": false, "questions": [q("radio_art", "allow"), q("artwork_lookup", "not_now"), q("radio_directory", "allow"), q("firmware_release", "allow"), q("web_links", "allow")]})
    }

    #[test]
    fn answer_needs_every_answer_unless_defaults_are_accepted() {
        let d = defaults_of(&state());
        let all = [
            "--radio-art",
            "allow",
            "--artwork-lookup",
            "not-now",
            "--radio-directory",
            "allow",
            "--firmware-release",
            "not-now",
            "--web-links",
            "allow",
        ];
        let b = body(&all, &d).unwrap();
        assert_eq!(
            b,
            json!({"radio_art": "allow", "artwork_lookup": "not_now", "radio_directory": "allow", "firmware_release": "not_now", "web_links": "allow"})
        );
        assert!(body(&["--radio-art", "allow"], &d)
            .unwrap_err()
            .contains("--artwork-lookup is missing"));
        assert!(body(&[], &d).unwrap_err().contains("answer every question"));
        let dflt = body(&["--defaults"], &d).unwrap();
        assert_eq!(dflt["radio_directory"], "allow");
        assert_eq!(dflt["firmware_release"], "allow");
        assert_eq!(dflt["artwork_lookup"], "not_now");
        let over = body(&["--defaults", "--firmware-release", "not-now"], &d).unwrap();
        assert_eq!(over["firmware_release"], "not_now");
        assert_eq!(over["radio_art"], "allow");
    }

    #[test]
    fn answer_rejects_unknown_and_incomplete_flags() {
        let d = defaults_of(&state());
        assert!(body(&["--radio-art"], &d).unwrap_err().contains("needs"));
        assert!(body(&["--yes"], &d)
            .unwrap_err()
            .contains("unknown argument"));
        let beta4 = body(&["--defaults", "--updates", "not-now"], &d).unwrap();
        assert_eq!(
            beta4["firmware_release"], "not_now",
            "the beta.4 --updates flag still answers the update question"
        );
    }

    fn run_ask(script: &str) -> (Result<Value, String>, String) {
        let mut out = Vec::new();
        let r = ask(&state(), &mut script.as_bytes(), &mut out);
        (r, String::from_utf8(out).unwrap())
    }

    #[test]
    fn ask_goes_one_by_one_and_enter_keeps_the_default() {
        let (r, out) = run_ask("\n\n\n\n\n");
        assert_eq!(
            r.unwrap(),
            json!({"radio_art": "allow", "artwork_lookup": "not_now", "radio_directory": "allow", "firmware_release": "allow", "web_links": "allow"})
        );
        for i in 1..=5 {
            assert!(out.contains(&format!("{i}/5")), "{out}");
        }
        assert!(
            out.contains("[Y/n]") && out.contains("[y/N]"),
            "the default is shown: {out}"
        );
    }

    #[test]
    fn ask_takes_explicit_answers_and_reasks_on_nonsense() {
        let (r, out) = run_ask("n\nyes\nmaybe\nNot-Now\nallow\nno\n");
        let b = r.unwrap();
        assert_eq!(b["radio_art"], "not_now");
        assert_eq!(b["artwork_lookup"], "allow");
        assert_eq!(b["radio_directory"], "not_now");
        assert_eq!(b["firmware_release"], "allow");
        assert_eq!(b["web_links"], "not_now");
        assert!(out.contains("Please answer y or n"), "{out}");
    }

    #[test]
    fn ask_saves_nothing_if_input_ends_early() {
        let (r, _) = run_ask("y\ny\n");
        assert!(r.unwrap_err().contains("nothing was saved"));
    }

    #[test]
    fn error_text_unwraps_api_errors() {
        assert_eq!(err_text("{\"error\":\"nope\"}"), "nope");
        assert_eq!(err_text("plain"), "plain");
    }
}
