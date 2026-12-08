// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! `trillium-base firstrun ...`: the first-start questions from the command line, through the
//! same API as the console's welcome card (docs/first-run.md).

use serde_json::{json, Value};

pub const USAGE: &str = "firstrun [status | answer --radio-directory allow|not-now --updates allow|not-now] [--json]";

type Http = fn(&str, &str, Option<String>) -> Result<String, String>;

fn yn(v: &Value) -> &'static str {
    if v.as_bool() == Some(true) { "on" } else { "off" }
}

fn show(v: &Value) {
    if v["done"] == true {
        match v["how"].as_str() {
            Some("migrated") => println!("First start: not asked (this unit was already set up; its settings were kept)."),
            _ => println!("First start: answered{}.", v["at"].as_str().filter(|a| !a.is_empty()).map(|a| format!(" at {a}")).unwrap_or_default()),
        }
    } else {
        println!("First start: not answered yet. The station directory and update checks stay off until you answer\n(open the console, or: trillium-base firstrun answer --radio-directory allow|not-now --updates allow|not-now).");
    }
    let c = &v["current"];
    println!("  station directory        {}", yn(&c["radio_directory"]));
    println!("  firmware release check   {}", yn(&c["firmware_release"]));
    println!("  update check mode        {}", c["updates_mode"].as_str().unwrap_or("off"));
}

/// Build the POST body, or say what is wrong with the arguments.
pub fn body(args: &[&str]) -> Result<Value, String> {
    let (mut dir, mut upd) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match *a {
            "--radio-directory" => dir = Some(it.next().ok_or("--radio-directory needs allow or not-now")?.to_string()),
            "--updates" => upd = Some(it.next().ok_or("--updates needs allow or not-now")?.to_string()),
            "--json" => {}
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    let norm = |v: String| v.replace('-', "_");
    Ok(json!({
        "radio_directory": norm(dir.ok_or("answer both questions: --radio-directory allow|not-now and --updates allow|not-now")?),
        "updates": norm(upd.ok_or("answer both questions: --radio-directory allow|not-now and --updates allow|not-now")?),
    }))
}

fn err_text(e: &str) -> String {
    serde_json::from_str::<Value>(e).ok().and_then(|v| v["error"].as_str().map(String::from)).unwrap_or_else(|| e.to_string())
}

pub fn run(args: &[&str], http: Http) -> i32 {
    let json_out = args.contains(&"--json");
    let (cmd, rest) = match args.split_first() {
        Some((c, r)) if !c.starts_with("--") => (*c, r),
        _ => ("status", args),
    };
    let res = match cmd {
        "status" => http("GET", "/firstrun", None),
        "answer" => match body(rest) {
            Ok(b) => http("POST", "/firstrun", Some(b.to_string())),
            Err(e) => {
                eprintln!("firstrun: {e}");
                return 2;
            }
        },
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

    #[test]
    fn answer_body() {
        let b = body(&["--radio-directory", "allow", "--updates", "not-now"]).unwrap();
        assert_eq!(b, json!({"radio_directory": "allow", "updates": "not_now"}));
    }

    #[test]
    fn answer_needs_both_and_known_flags() {
        assert!(body(&["--updates", "allow"]).unwrap_err().contains("both questions"));
        assert!(body(&[]).unwrap_err().contains("both questions"));
        assert!(body(&["--radio-directory"]).unwrap_err().contains("needs"));
        assert!(body(&["--yes"]).unwrap_err().contains("unknown argument"));
    }

    #[test]
    fn error_text_unwraps_api_errors() {
        assert_eq!(err_text("{\"error\":\"nope\"}"), "nope");
        assert_eq!(err_text("plain"), "plain");
    }
}
