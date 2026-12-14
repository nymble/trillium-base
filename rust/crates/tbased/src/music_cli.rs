// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! `trillium-base music ...`: the music library and player from the command line.
//! Included into tbasectl; talks to tbased's /api/v1/music endpoints.

use serde_json::{json, Value};

type Http<'a> = &'a dyn Fn(&str, &str, Option<String>) -> Result<String, String>;

pub const USAGE: &str = "music [status | scan [--wait] | sources | albums | artists | songs | takes | streams | search TEXT.. | playlists | \
play album|artist|track|take|stream|playlist ID | play url URL | play TEXT.. | add KIND ID | next-up KIND ID | queue [clear] | \
toggle | pause | resume | stop | next | prev | seek SECS | vol N | repeat on|off | shuffle on|off | stream add NAME URL | stream rm ID | \
outputs | output dac|NAME.. | output-volume NAME PERCENT | sessions | reconnect NAME | take rm ID | trash | trash restore ID | trash empty --yes | libraries | library add library|folder PATH | library add smb HOST SHARE | discover | cache | cache budget GIB | cache evict | copy ALBUM_ID | pin ALBUM_ID | unpin ALBUM_ID | outbox | outbox new [--notes TEXT] [--playlist ID]]";

fn die(e: impl std::fmt::Display) -> ! {
    eprintln!("{e}");
    std::process::exit(1)
}

fn get(http: Http, path: &str) -> Value {
    serde_json::from_str(&http("GET", path, None).unwrap_or_else(|e| die(e))).unwrap_or_default()
}

fn post(http: Http, path: &str, body: Value) -> Value {
    serde_json::from_str(&http("POST", path, Some(body.to_string())).unwrap_or_else(|e| die(e)))
        .unwrap_or_default()
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

fn mmss(secs: f64) -> String {
    let t = secs.max(0.0) as u64;
    if t >= 3600 {
        format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
    } else {
        format!("{}:{:02}", t / 60, t % 60)
    }
}

fn qenc(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn print_status(v: &Value) {
    let l = &v["library"];
    println!(
        "library: {} albums, {} artists, {} songs ({}), {} recordings, {} streams, {} playlists",
        l["albums"],
        l["artists"],
        l["tracks"],
        mmss(l["duration"].as_f64().unwrap_or(0.0)),
        l["takes"],
        l["streams"],
        l["playlists"]
    );
    let sc = &v["scan"];
    if sc["running"].as_bool() == Some(true) {
        let seen = sc["files"].as_u64().unwrap_or(0);
        let total = sc["files_total"].as_u64().unwrap_or(0);
        let counts = if total > 0 {
            format!("{seen}/{total} files")
        } else {
            format!("{seen} files")
        };
        let mut extra = String::new();
        if sc["albums_found"].as_u64().unwrap_or(0) > 0 {
            extra.push_str(&format!(", {} albums", sc["albums_found"]));
        }
        if sc["rate"].as_f64().unwrap_or(0.0) > 0.0 {
            extra.push_str(&format!(", {}/s", sc["rate"]));
        }
        if sc["errors"].as_u64().unwrap_or(0) > 0 {
            extra.push_str(&format!(", {} errors", sc["errors"]));
        }
        let folder = s(sc, "folder");
        if !folder.is_empty() {
            extra.push_str(&format!(", in {folder}"));
        }
        println!("scan:    running ({}, {counts}{extra})", s(sc, "phase"),);
        if sc["stalled"].as_bool() == Some(true) {
            println!("         STALLED: no progress for {}s", sc["stalled_for"]);
        }
        if sc["queued"].as_bool() == Some(true) {
            println!("         another scan is queued after this one");
        }
    } else if !s(sc, "error").is_empty() {
        println!("scan:    error: {}", s(sc, "error"));
    }
    let p = &v["player"];
    if p["connected"].as_bool() != Some(true) {
        println!("player:  not reachable: {}", s(p, "error"));
        return;
    }
    let cur = &p["current"];
    let what = if cur.is_null() {
        "-".to_string()
    } else {
        format!("{} — {}", s(cur, "title"), s(cur, "subtitle"))
    };
    println!(
        "player:  {} {}  [{} / {}]  vol {}% (max {}%)",
        s(p, "state"),
        what,
        mmss(p["elapsed"].as_f64().unwrap_or(0.0)),
        mmss(p["duration"].as_f64().unwrap_or(0.0)),
        p["volume"],
        v["volume_max"]
    );
    if !s(cur, "live").is_empty() {
        println!("         on air: {}", s(cur, "live"));
    }
    if !s(p, "output_path").is_empty() {
        println!("output:  {}", s(p, "output_path"));
    }
    let o = &v["outputs"];
    if let Some(outs) = o["outputs"].as_array() {
        let used: Vec<String> = outs
            .iter()
            .filter(|x| x["used"].as_bool() == Some(true))
            .map(|x| {
                format!(
                    "{} ({} ch)",
                    s(x, "label"),
                    x["channels"].as_array().map(|a| a.len()).unwrap_or(0)
                )
            })
            .collect();
        println!(
            "to:      {}",
            if used.is_empty() {
                "no output present".to_string()
            } else {
                used.join(" + ")
            }
        );
    }
    if !v["recovered"].is_null() {
        println!(
            "note:    player {} at {}",
            s(&v["recovered"], "what"),
            v["recovered"]["at"]
        );
    }
    println!(
        "queue:   {} items{}{}",
        p["length"],
        if p["repeat"].as_bool() == Some(true) {
            ", repeat"
        } else {
            ""
        },
        if p["random"].as_bool() == Some(true) {
            ", shuffle"
        } else {
            ""
        }
    );
}

fn put(http: Http, path: &str, body: Value) -> Value {
    serde_json::from_str(&http("PUT", path, Some(body.to_string())).unwrap_or_else(|e| die(e)))
        .unwrap_or_default()
}

fn print_outputs(v: &Value) {
    for o in v["outputs"].as_array().cloned().unwrap_or_default() {
        let mark = if o["used"].as_bool() == Some(true) {
            "*"
        } else if o["chosen"].as_bool() == Some(true) {
            "?"
        } else {
            " "
        };
        let ch = o["channels"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|c| c.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        let vol = o["volume"]
            .as_f64()
            .map(|v| format!("{:>3.0}%", v * 100.0))
            .unwrap_or_else(|| "  - ".into());
        println!(
            "{mark} {:<10} {:<28} {:<10} {} {}",
            s(&o, "kind"),
            s(&o, "label"),
            ch,
            vol,
            s(&o, "name")
        );
    }
    for c in v["unclaimed_cards"].as_array().cloned().unwrap_or_default() {
        println!(
            "! card {} {} is attached but PipeWire has not set it up",
            c["card"],
            s(&c, "name")
        );
    }
    if let Some(m) = v["missing"].as_array().filter(|m| !m.is_empty()) {
        println!(
            "chosen but not present: {}",
            m.iter()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
}

fn control(http: Http, action: &str, value: Option<f64>) {
    let v = post(
        http,
        "/music/control",
        json!({ "action": action, "value": value }),
    );
    if v["capped"].as_bool() == Some(true) {
        println!("volume capped at {}%", v["volume_max"]);
    }
    let p = &v["player"];
    println!("{} vol {}%", s(p, "state"), p["volume"]);
}

fn play(http: Http, kind: &str, id: &str, mode: &str) {
    let body = json!({ "kind": kind, "id": id, "mode": mode });
    let r = http("POST", "/music/play", Some(body.to_string())).unwrap_or_else(|e| die(e));
    let v: Value = serde_json::from_str(&r).unwrap_or_default();
    println!(
        "{} {} item(s)",
        if mode == "replace" {
            "playing"
        } else {
            "queued"
        },
        v["queued"]
    );
}

pub fn run(args: &[&str], http: Http) {
    match args {
        [] | ["status"] => print_status(&get(http, "/music/status")),
        ["scan"] => println!("{}", post(http, "/music/scan", json!({}))),
        ["scan", "--wait"] => {
            post(http, "/music/scan", json!({}));
            loop {
                std::thread::sleep(std::time::Duration::from_millis(700));
                let v = get(http, "/music/status");
                if v["scan"]["running"].as_bool() != Some(true) {
                    if let Some(last) = v["scan"]["last"].as_object() {
                        for src in last
                            .get("sources")
                            .and_then(|x| x.as_array())
                            .cloned()
                            .unwrap_or_default()
                        {
                            println!("{:<18} {:<8} files {:<6} added {:<5} changed {:<5} removed {:<5} unreadable {}", s(&src, "id"), s(&src, "state"), src["files"], src["added"], src["changed"], src["removed"], src["unreadable"]);
                        }
                        println!("{} albums, {} songs, {} recordings, {} streams, {} new thumbnails in {:.1} s", last["albums"], last["tracks"], last["takes"], last["streams"], last["art_made"], last["seconds"].as_f64().unwrap_or(0.0));
                    }
                    if !s(&v["scan"], "error").is_empty() {
                        die(s(&v["scan"], "error"));
                    }
                    break;
                }
            }
        }
        ["sources"] => {
            let v = get(http, "/music/sources");
            println!("config: {}", s(&v, "file"));
            for x in v["sources"].as_array().cloned().unwrap_or_default() {
                println!(
                    "{:<18} {:<7} {:<10} {:<8} files {:<6} {}",
                    s(&x, "id"),
                    s(&x, "kind"),
                    s(&x, "collection"),
                    x["state"]
                        .as_str()
                        .unwrap_or(if x["present"].as_bool() == Some(true) {
                            "new"
                        } else {
                            "offline"
                        }),
                    x["files"],
                    s(&x, "path")
                );
            }
        }
        ["albums"] => {
            for a in get(http, "/music/albums")["albums"]
                .as_array()
                .cloned()
                .unwrap_or_default()
            {
                println!(
                    "{:<20} {:<28} {:<40} {:>4} {:>3} tracks {:>8}  {}",
                    a["id"],
                    s(&a, "artist"),
                    s(&a, "title"),
                    a["year"],
                    a["tracks"],
                    mmss(a["duration"].as_f64().unwrap_or(0.0)),
                    s(&a, "format")
                );
            }
        }
        ["artists"] => {
            for a in get(http, "/music/artists")["artists"]
                .as_array()
                .cloned()
                .unwrap_or_default()
            {
                println!(
                    "{:<20} {:<32} {} albums, {} songs",
                    a["id"],
                    s(&a, "name"),
                    a["albums"],
                    a["tracks"]
                );
            }
        }
        ["songs"] => {
            for t in get(http, "/music/tracks?limit=5000")["tracks"]
                .as_array()
                .cloned()
                .unwrap_or_default()
            {
                println!(
                    "{:<8} {:<40} {:<26} {:<30} {:>8}",
                    t["id"],
                    s(&t, "title"),
                    s(&t, "artist"),
                    s(&t, "album"),
                    mmss(t["duration"].as_f64().unwrap_or(0.0))
                );
            }
        }
        ["takes"] => {
            let v = get(http, "/music/takes");
            println!("location: {}", s(&v, "location"));
            for t in v["takes"].as_array().cloned().unwrap_or_default() {
                println!(
                    "{:<28} {:<10} {:<16} {:>8}  {}",
                    s(&t, "id"),
                    s(&t, "session"),
                    s(&t, "title"),
                    mmss(t["duration"].as_f64().unwrap_or(0.0)),
                    s(&t, "scene")
                );
            }
        }
        ["streams"] => {
            for t in get(http, "/music/streams")["streams"]
                .as_array()
                .cloned()
                .unwrap_or_default()
            {
                println!("{:<20} {:<32} {}", t["id"], s(&t, "name"), s(&t, "url"));
            }
        }
        ["stream", "add", name, url] => println!(
            "{}",
            post(http, "/music/streams", json!({ "name": name, "url": url }))
        ),
        ["stream", "rm", id] => println!(
            "{}",
            http("DELETE", &format!("/music/streams/{}", qenc(id)), None)
                .unwrap_or_else(|e| die(e))
        ),
        ["playlists"] => {
            for p in get(http, "/music/playlists")["playlists"]
                .as_array()
                .cloned()
                .unwrap_or_default()
            {
                println!(
                    "{:<6} {:<32} {} items {}",
                    p["id"],
                    s(&p, "name"),
                    p["count"],
                    mmss(p["duration"].as_f64().unwrap_or(0.0))
                );
            }
        }
        ["search", q @ ..] if !q.is_empty() => {
            let v = get(http, &format!("/music/search?q={}", qenc(&q.join(" "))));
            for a in v["artists"].as_array().cloned().unwrap_or_default() {
                println!("artist  {:<20} {}", a["id"], s(&a, "name"));
            }
            for a in v["albums"].as_array().cloned().unwrap_or_default() {
                println!(
                    "album   {:<20} {} — {}",
                    a["id"],
                    s(&a, "title"),
                    s(&a, "artist")
                );
            }
            for t in v["tracks"].as_array().cloned().unwrap_or_default() {
                println!(
                    "track   {:<20} {} — {} ({})",
                    t["id"],
                    s(&t, "title"),
                    s(&t, "artist"),
                    s(&t, "album")
                );
            }
            for t in v["takes"].as_array().cloned().unwrap_or_default() {
                println!(
                    "take    {:<20} {} ({})",
                    s(&t, "id"),
                    s(&t, "title"),
                    s(&t, "session")
                );
            }
            for t in v["streams"].as_array().cloned().unwrap_or_default() {
                println!("stream  {:<20} {}", t["id"], s(&t, "name"));
            }
        }
        ["play", "url", url] => play(http, "url", url, "replace"),
        ["play", kind @ ("album" | "artist" | "track" | "take" | "stream" | "playlist"), id] => {
            play(http, kind, id, "replace")
        }
        ["add", kind, id] => play(http, kind, id, "append"),
        ["next-up", kind, id] => play(http, kind, id, "next"),
        ["play"] => control(http, "play", None),
        ["play", q @ ..] => {
            // Free text: first album, then song, then stream that matches.
            let v = get(http, &format!("/music/search?q={}", qenc(&q.join(" "))));
            if let Some(a) = v["albums"].get(0) {
                println!("{} — {}", s(a, "title"), s(a, "artist"));
                play(http, "album", &a["id"].to_string(), "replace");
            } else if let Some(t) = v["tracks"].get(0) {
                println!("{} — {}", s(t, "title"), s(t, "artist"));
                play(http, "track", &t["id"].to_string(), "replace");
            } else if let Some(t) = v["streams"].get(0) {
                println!("{}", s(t, "name"));
                play(http, "stream", &t["id"].to_string(), "replace");
            } else {
                die(format!("nothing matches {:?}", q.join(" ")));
            }
        }
        ["queue"] => {
            let st = get(http, "/music/status");
            let cur = st["player"]["pos"].as_i64().unwrap_or(-1);
            for e in get(http, "/music/queue")["queue"]
                .as_array()
                .cloned()
                .unwrap_or_default()
            {
                let mark = if e["pos"].as_i64() == Some(cur) {
                    ">"
                } else {
                    " "
                };
                println!(
                    "{mark}{:>3}  {:<40} {:<40} {:>8}",
                    e["pos"],
                    s(&e, "title"),
                    s(&e, "subtitle"),
                    mmss(e["duration"].as_f64().unwrap_or(0.0))
                );
            }
        }
        ["queue", "clear"] => println!(
            "{}",
            http("DELETE", "/music/queue", None).unwrap_or_else(|e| die(e))
        ),
        [a @ ("toggle" | "pause" | "stop" | "next" | "prev")] => control(http, a, None),
        ["resume"] => control(http, "play", None),
        ["seek", secs] => control(
            http,
            "seek",
            Some(secs.parse().unwrap_or_else(|_| die("seek SECONDS"))),
        ),
        ["vol" | "volume", n] => control(
            http,
            "volume",
            Some(n.parse().unwrap_or_else(|_| die("vol 0-100"))),
        ),
        ["repeat", v] => control(http, "repeat", Some((*v == "on") as u8 as f64)),
        ["shuffle", v] => control(http, "random", Some((*v == "on") as u8 as f64)),
        ["outputs"] => print_outputs(&get(http, "/music/outputs")),
        ["sessions"] => {
            let v = get(http, "/audio/pipewire");
            for x in v["sessions"].as_array().cloned().unwrap_or_default() {
                println!(
                    "{:<12} {:<11} {:<14} node {} {} rtsp={} udp={} {}",
                    s(&x, "host"),
                    s(&x, "state"),
                    s(&x, "role"),
                    x["node_id"],
                    s(&x, "node_state"),
                    x["rtsp"],
                    x["udp_sockets"],
                    s(&x, "reason")
                );
            }
            for x in v["services"].as_array().cloned().unwrap_or_default() {
                println!("{:<30} {}", s(&x, "unit"), s(&x, "state"));
            }
        }
        ["reconnect", name] => {
            let all = get(http, "/music/outputs");
            let l = name.to_lowercase();
            let list: Vec<Value> = all["outputs"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|x| s(x, "kind") == "airplay")
                .collect();
            let hit = list
                .iter()
                .find(|x| s(x, "name") == *name || s(x, "label").to_lowercase() == l)
                .or_else(|| {
                    list.iter()
                        .find(|x| s(x, "label").to_lowercase().starts_with(&l))
                })
                .unwrap_or_else(|| {
                    die(format!(
                        "no AirPlay speaker matches {name:?} (see: trillium-base music outputs)"
                    ))
                });
            println!(
                "{}",
                post(
                    http,
                    "/music/outputs/reconnect",
                    json!({ "name": s(hit, "name") })
                )
            );
        }
        ["output-volume", name, pct] => {
            let all = get(http, "/music/outputs");
            let l = name.to_lowercase();
            let list = all["outputs"].as_array().cloned().unwrap_or_default();
            let hit = list
                .iter()
                .find(|x| s(x, "name") == *name || s(x, "label").to_lowercase() == l)
                .or_else(|| {
                    list.iter()
                        .find(|x| s(x, "label").to_lowercase().starts_with(&l))
                })
                .unwrap_or_else(|| {
                    die(format!(
                        "no output matches {name:?} (see: trillium-base music outputs)"
                    ))
                });
            let v: f64 = pct
                .parse()
                .unwrap_or_else(|_| die("output-volume NAME 0-100"));
            put(
                http,
                "/music/outputs/volume",
                json!({ "name": s(hit, "name"), "volume": (v / 100.0).clamp(0.0, 1.0) }),
            );
            print_outputs(&get(http, "/music/outputs"));
        }
        ["output", "dac"] => print_outputs(&put(http, "/music/outputs", json!({ "outputs": [] }))),
        ["output", names @ ..] if !names.is_empty() => {
            let all = get(http, "/music/outputs");
            let list = all["outputs"].as_array().cloned().unwrap_or_default();
            let mut pick = vec![];
            for n in names {
                let l = n.to_lowercase();
                let hit = list
                    .iter()
                    .find(|x| s(x, "name") == *n || (*n == "dac" && s(x, "kind") == "dac"))
                    .or_else(|| {
                        list.iter()
                            .find(|x| s(x, "label").to_lowercase().starts_with(&l))
                    })
                    .or_else(|| {
                        list.iter()
                            .find(|x| s(x, "label").to_lowercase().contains(&l))
                    });
                match hit {
                    Some(x) => pick.push(s(x, "name").to_string()),
                    None => die(format!(
                        "no output matches {n:?} (see: trillium-base music outputs)"
                    )),
                }
            }
            print_outputs(&put(http, "/music/outputs", json!({ "outputs": pick })));
        }
        ["take", "rm" | "delete", id] => {
            let v: Value = serde_json::from_str(
                &http("DELETE", &format!("/music/takes/{}", qenc(id)), None)
                    .unwrap_or_else(|e| die(e)),
            )
            .unwrap_or_default();
            println!(
                "moved to trash: {}  (undo: trillium-base music trash restore {})",
                s(&v["trash"], "title"),
                s(&v["trash"], "id")
            );
        }
        ["trash"] => {
            let v = get(http, "/music/trash");
            for e in v["items"].as_array().cloned().unwrap_or_default() {
                println!(
                    "{:<44} {:<18} {:>8.1} MB  {}",
                    s(&e, "id"),
                    s(&e, "title"),
                    e["bytes"].as_f64().unwrap_or(0.0) / 1e6,
                    s(&e, "original")
                );
            }
            println!(
                "{:.1} MB in the trash",
                v["bytes"].as_f64().unwrap_or(0.0) / 1e6
            );
        }
        ["trash", "restore", id] => println!(
            "{}",
            post(
                http,
                &format!("/music/trash/{}/restore", qenc(id)),
                json!({})
            )
        ),
        ["trash", "empty", "--yes"] => println!(
            "{}",
            post(http, "/music/trash/empty", json!({ "confirm": "delete" }))
        ),
        ["libraries" | "library"] => {
            let v = get(http, "/music/libraries");
            println!("outbox: {}", s(&v, "outbox_dir"));
            for x in v["libraries"].as_array().cloned().unwrap_or_default() {
                println!(
                    "{:<18} {:<8} {:<16} {:<8} {}",
                    s(&x, "id"),
                    s(&x, "kind"),
                    s(&x, "library_id"),
                    s(&x, "state"),
                    s(&x, "path")
                );
            }
            let c = &v["cache"];
            println!(
                "cache:  used {:.2} GiB / budget {:.2} GiB (estimate {:.2} GiB from free space{})",
                c["used_bytes"].as_u64().unwrap_or(0) as f64 / 1e9,
                c["budget_bytes"].as_u64().unwrap_or(0) as f64 / 1e9,
                c["estimate_bytes"].as_u64().unwrap_or(0) as f64 / 1e9,
                if c["on_library_drive"].as_bool() == Some(true) {
                    " on the library drive"
                } else {
                    ""
                }
            );
        }
        ["library", "add", "smb", host, share] => println!(
            "{}",
            post(
                http,
                "/music/libraries",
                json!({"kind":"smb","host":host,"share":share})
            )
        ),
        ["library", "add", kind, path] if matches!(*kind, "library" | "folder") => {
            println!(
                "{}",
                post(http, "/music/libraries", json!({"kind":kind,"path":path}))
            );
        }
        ["discover"] => {
            let v = get(http, "/music/discover");
            for x in v["found"].as_array().cloned().unwrap_or_default() {
                println!(
                    "{:<22} {:<28} {:<20} {:<16} {}",
                    s(&x, "service"),
                    s(&x, "name"),
                    s(&x, "host"),
                    s(&x, "address"),
                    s(&x, "library_id")
                );
            }
            if v["found"].as_array().map(|a| a.is_empty()).unwrap_or(true) {
                println!("nothing new (addresses are hints only; nothing was added)");
            }
        }
        ["cache"] => {
            let c = get(http, "/music/cache");
            println!("path      {}", s(&c, "path"));
            println!(
                "used      {:.2} GiB ({} items, {} pinned)",
                c["used_bytes"].as_u64().unwrap_or(0) as f64 / 1e9,
                c["items"],
                c["pinned"]
            );
            println!(
                "budget    {:.2} GiB{}",
                c["budget_bytes"].as_u64().unwrap_or(0) as f64 / 1e9,
                if c["budget_set"].as_bool() == Some(true) {
                    ""
                } else {
                    " (estimate, not yet set)"
                }
            );
            println!(
                "estimate  {:.2} GiB from {:.2} GiB free{}",
                c["estimate_bytes"].as_u64().unwrap_or(0) as f64 / 1e9,
                c["free_bytes"].as_u64().unwrap_or(0) as f64 / 1e9,
                if c["on_library_drive"].as_bool() == Some(true) {
                    " on the library drive"
                } else {
                    " on this unit (capped at 2 GiB)"
                }
            );
        }
        ["cache", "budget", gib] => {
            let n: f64 = gib.parse().unwrap_or_else(|_| die("cache budget GIB"));
            let v = put(
                http,
                "/music/cache",
                json!({"budget_bytes": (n * 1024.0 * 1024.0 * 1024.0) as u64}),
            );
            println!(
                "budget {:.2} GiB",
                v["budget_bytes"].as_u64().unwrap_or(0) as f64 / 1e9
            );
        }
        ["cache", "evict"] => println!("{}", post(http, "/music/cache/evict", json!({}))),
        ["copy", id] => println!(
            "{}",
            post(http, &format!("/music/albums/{}/copy", qenc(id)), json!({}))
        ),
        ["pin", id] => println!(
            "{}",
            post(http, &format!("/music/albums/{}/pin", qenc(id)), json!({}))
        ),
        ["unpin", id] => {
            let r = http("DELETE", &format!("/music/albums/{}/pin", qenc(id)), None)
                .unwrap_or_else(|e| die(e));
            println!("{r}");
        }
        ["outbox"] => {
            let v = get(http, "/music/outbox");
            println!("dir: {}", s(&v, "dir"));
            for b in v["bundles"].as_array().cloned().unwrap_or_default() {
                println!(
                    "{:<24} reports {} playlists {}  {}",
                    s(&b, "name"),
                    b["reports"],
                    b["playlists"],
                    s(&b, "path")
                );
            }
        }
        ["outbox", "new"] => println!("{}", post(http, "/music/outbox", json!({}))),
        ["outbox", "new", "--notes", notes] => {
            println!("{}", post(http, "/music/outbox", json!({"notes": notes})))
        }
        ["outbox", "new", "--playlist", id] => {
            let pid: i64 = id.parse().unwrap_or_else(|_| die("playlist ID"));
            println!(
                "{}",
                post(http, "/music/outbox", json!({"playlist_id": pid}))
            );
        }
        _ => {
            eprintln!("usage: trillium-base {USAGE}");
            std::process::exit(2);
        }
    }
}
