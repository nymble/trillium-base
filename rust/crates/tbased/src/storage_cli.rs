// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! `trillium-base storage ...`: the drive manager from the command line, through the same
//! API as Settings > Drives (docs/storage.md). Long operations are waited for and their
//! result printed; the exit status is 1 when the drive ends in an error.

use serde_json::{json, Value};

pub const USAGE: &str = "storage [list | add UUID NAME [--role R] [--rw] | eject NAME [--keep-power] | attach NAME | check NAME | repair NAME --yes | rename NAME NEW | set NAME role|access|auto VALUE | forget NAME --yes | ignore UUID | unignore UUID] [--json]";

type Http = fn(&str, &str, Option<String>) -> Result<String, String>;

fn gb(b: Option<u64>) -> String {
    b.map(|b| format!("{:.1} GB", b as f64 / 1e9))
        .unwrap_or_else(|| "—".into())
}

fn list(v: &Value) {
    let ds = v["drives"].as_array().cloned().unwrap_or_default();
    if ds.is_empty() {
        println!("No registered drives.");
    }
    for d in ds {
        println!(
            "{:<12} {:<22} {:<8} {:<3} {:<22} free {} of {}  health {}",
            d["name"].as_str().unwrap_or(""),
            d["label"].as_str().unwrap_or(""),
            d["role"].as_str().unwrap_or(""),
            d["access"].as_str().unwrap_or(""),
            d["mount"].as_str().unwrap_or(""),
            gb(d["avail"].as_u64()),
            gb(d["fssize"].as_u64()),
            d["health"].as_str().unwrap_or("unknown"),
        );
        if let Some(m) = d["message"].as_str().filter(|m| !m.is_empty()) {
            println!("             {m}");
        }
    }
    for n in v["new"].as_array().into_iter().flatten() {
        println!(
            "new drive    {} ({}, {}, {}){}   add: trillium-base storage add {} NAME",
            n["label"].as_str().unwrap_or(""),
            n["uuid"].as_str().unwrap_or(""),
            n["fstype"].as_str().unwrap_or(""),
            gb(n["size"].as_u64()),
            n["mounted_at"]
                .as_str()
                .filter(|m| !m.is_empty())
                .map(|m| format!(", mounted by the system at {m}"))
                .unwrap_or_default(),
            n["uuid"].as_str().unwrap_or(""),
        );
    }
}

/// Poll until the drive has no operation running (up to 10 minutes for a repair).
fn wait(http: Http, name: &str) -> i32 {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(600);
    std::thread::sleep(std::time::Duration::from_millis(400));
    loop {
        let v: Value = match http("GET", "/storage/drives", None)
            .and_then(|b| serde_json::from_str(&b).map_err(|e| e.to_string()))
        {
            Ok(v) => v,
            Err(e) => {
                eprintln!("storage: {e}");
                return 1;
            }
        };
        let d = v["drives"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|d| d["name"] == name || d["uuid"] == name)
            .cloned();
        let Some(d) = d else {
            println!("{name}: no longer registered.");
            return 0;
        };
        if d["busy"].is_null() || std::time::Instant::now() > end {
            println!(
                "{}: {}{}",
                d["name"].as_str().unwrap_or(name),
                d["label"].as_str().unwrap_or(""),
                d["message"]
                    .as_str()
                    .filter(|m| !m.is_empty()
                        && !m
                            .trim_end_matches('.')
                            .eq_ignore_ascii_case(d["label"].as_str().unwrap_or("")))
                    .map(|m| format!(" — {m}"))
                    .unwrap_or_default()
            );
            return if d["state"] == "error" { 1 } else { 0 };
        }
        std::thread::sleep(std::time::Duration::from_millis(700));
    }
}

pub fn run(args: &[&str], http: Http) -> i32 {
    let json_out = args.contains(&"--json");
    let a: Vec<&str> = args.iter().copied().filter(|x| *x != "--json").collect();
    let post = |path: String, body: Value| http("POST", &path, Some(body.to_string()));
    let done = |r: Result<String, String>, name: &str, waits: bool| -> i32 {
        match r {
            Err(e) => {
                let msg = e
                    .split_once(": ")
                    .and_then(|(_, j)| serde_json::from_str::<Value>(j).ok())
                    .and_then(|v| v["error"].as_str().map(String::from))
                    .unwrap_or(e);
                eprintln!("storage: {msg}");
                1
            }
            Ok(_) if waits => wait(http, name),
            Ok(b) => {
                if json_out {
                    println!("{b}");
                } else if let Ok(v) = serde_json::from_str::<Value>(&b) {
                    list(&v);
                }
                0
            }
        }
    };
    match a.as_slice() {
        [] | ["list"] => match http("GET", "/storage/drives", None) {
            Ok(b) if json_out => {
                println!("{b}");
                0
            }
            Ok(b) => {
                list(&serde_json::from_str(&b).unwrap_or_default());
                0
            }
            Err(e) => {
                eprintln!("storage: {e}");
                1
            }
        },
        ["add", uuid, name, rest @ ..] => {
            let role = rest
                .iter()
                .position(|x| *x == "--role")
                .and_then(|i| rest.get(i + 1))
                .copied()
                .unwrap_or("library");
            let access = if rest.contains(&"--rw") { "rw" } else { "ro" };
            done(
                post(
                    "/storage/drives".into(),
                    json!({ "uuid": uuid, "name": name, "role": role, "access": access }),
                ),
                name,
                true,
            )
        }
        ["eject", name, rest @ ..] => done(
            post(
                format!("/storage/drives/{name}/eject"),
                json!({ "power_off": !rest.contains(&"--keep-power") }),
            ),
            name,
            true,
        ),
        ["attach", name] => done(
            post(format!("/storage/drives/{name}/attach"), json!({})),
            name,
            true,
        ),
        ["check", name] => done(
            post(format!("/storage/drives/{name}/check"), json!({})),
            name,
            true,
        ),
        ["repair", name, "--yes"] => done(
            post(
                format!("/storage/drives/{name}/repair"),
                json!({ "confirm": true }),
            ),
            name,
            true,
        ),
        ["repair", _] => {
            eprintln!("Repair changes the filesystem; add --yes to go ahead.");
            2
        }
        ["rename", name, new] => done(
            post(
                format!("/storage/drives/{name}/edit"),
                json!({ "name": new }),
            ),
            name,
            false,
        ),
        ["set", name, "role", v] => done(
            post(format!("/storage/drives/{name}/edit"), json!({ "role": v })),
            name,
            false,
        ),
        ["set", name, "access", v] => done(
            post(
                format!("/storage/drives/{name}/edit"),
                json!({ "access": v }),
            ),
            name,
            false,
        ),
        ["set", name, "auto", v] => done(
            post(
                format!("/storage/drives/{name}/edit"),
                json!({ "auto": *v == "on" || *v == "true" }),
            ),
            name,
            false,
        ),
        ["forget", name, "--yes"] => done(
            post(
                format!("/storage/drives/{name}/forget"),
                json!({ "confirm": true }),
            ),
            name,
            true,
        ),
        ["forget", _] => {
            eprintln!(
                "Forget unregisters the drive (files are not touched); add --yes to go ahead."
            );
            2
        }
        ["ignore", uuid] => done(
            post("/storage/ignore".into(), json!({ "uuid": uuid })),
            uuid,
            false,
        ),
        ["unignore", uuid] => done(
            post(
                "/storage/ignore".into(),
                json!({ "uuid": uuid, "undo": true }),
            ),
            uuid,
            false,
        ),
        _ => {
            eprintln!("usage: trillium-base {USAGE}");
            2
        }
    }
}
