// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! `trillium-base eq ...`: the Output chain (per-speaker EQ, delay, polarity and trim) and
//! the speaker measurement tools, from the command line. Included into tbasectl; talks to
//! tbased's /api/v1/eq endpoints. Nothing here changes a volume. Every command checks its
//! input before it calls tbased, and tbased checks it again.

use serde_json::{json, Value};

type Http<'a> = &'a dyn Fn(&str, &str, Option<String>) -> Result<String, String>;

pub const USAGE: &str = "eq [status | show ID | setup SPEAKER [--id ID] [--label TEXT] | on ID | off ID | rm ID --yes | flat ID --yes | \
band ID add TYPE HZ Q DB [--ch both|left|right] | band ID set N key=value.. | band ID rm N | band ID on|off N | \
delay ID MS | invert ID on|off | trim ID DB | import ID FILE|- [--add] | export ID [FILE] | check ID | tap [source|heard] | \
mic | cal [list | fetch SERIAL | import FILE [--angle 0|90] | show ID [--points|--json] | rm ID] | measure SPEAKER|ID left|right|both --yes [--mic NODE] [--cal ID] [--label TEXT] [--position TEXT] [--level DBFS] [--through-chain] | \
measurements [list | show ID | rm ID]]";

fn die(e: impl std::fmt::Display) -> ! {
    eprintln!("{e}");
    std::process::exit(1)
}

fn call(http: Http, method: &str, path: &str, body: Option<Value>) -> Value {
    let r = http(method, path, body.map(|b| b.to_string())).unwrap_or_else(|e| {
        // tbased answers {"error": "..."}: show the sentence, not the envelope.
        let msg = e
            .split_once(": ")
            .and_then(|(_, b)| serde_json::from_str::<Value>(b).ok())
            .and_then(|v| v["error"].as_str().map(|s| s.to_string()));
        die(msg.unwrap_or(e))
    });
    serde_json::from_str(&r).unwrap_or(Value::String(r))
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

fn num(s: &str, what: &str, lo: f64, hi: f64) -> f64 {
    match s.parse::<f64>() {
        Ok(v) if v.is_finite() && v >= lo && v <= hi => v,
        Ok(_) => die(format!("{what} must be between {lo} and {hi}")),
        Err(_) => die(format!("{what} must be a number, got \"{s}\"")),
    }
}

fn onoff(s: &str, what: &str) -> bool {
    match s {
        "on" => true,
        "off" => false,
        _ => die(format!("usage: {what} on|off")),
    }
}

fn opt<'a>(args: &'a [&'a str], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| *a == flag)
        .and_then(|i| args.get(i + 1).copied())
}

const TYPES: [&str; 7] = [
    "peak",
    "lowshelf",
    "highshelf",
    "lowpass",
    "highpass",
    "notch",
    "allpass",
];

fn btype(s: &str) -> &'static str {
    let t = match s {
        "bell" | "pk" | "peaking" => "peak",
        "ls" | "low-shelf" => "lowshelf",
        "hs" | "high-shelf" => "highshelf",
        "lp" | "low-pass" => "lowpass",
        "hp" | "high-pass" => "highpass",
        "no" => "notch",
        "ap" => "allpass",
        o => o,
    };
    TYPES
        .iter()
        .find(|x| **x == t)
        .copied()
        .unwrap_or_else(|| die(format!("band type must be one of: {}", TYPES.join(", "))))
}

fn chain(http: Http, id: &str) -> Value {
    let st = call(http, "GET", "/eq", None);
    st["chains"]
        .as_array()
        .and_then(|a| a.iter().find(|c| c["id"] == id))
        .cloned()
        .unwrap_or_else(|| die(format!("no Output chain called \"{id}\" (see: eq status)")))
}

fn save(http: Http, id: &str, mut c: Value) -> Value {
    for k in ["state", "error", "delay_samples", "curve", "flat", "id"] {
        c.as_object_mut().map(|o| o.remove(k));
    }
    call(http, "PUT", &format!("/eq/outputs/{}", qenc(id)), Some(c))
}

fn show_chain(c: &Value) {
    let f = |k: &str| c[k].as_f64().unwrap_or(0.0);
    println!(
        "{}  ({})  speaker: {}  [{}]{}",
        c["id"].as_str().unwrap_or(""),
        c["label"].as_str().unwrap_or(""),
        c["output"].as_str().unwrap_or(""),
        c["state"].as_str().unwrap_or(""),
        c["error"]
            .as_str()
            .map(|e| format!("  error: {e}"))
            .unwrap_or_default()
    );
    println!(
        "  delay {:.3} ms ({} samples)   polarity {}   trim {:+.2} dB",
        f("delay_ms"),
        c["delay_samples"].as_u64().unwrap_or(0),
        if c["invert"].as_bool() == Some(true) {
            "inverted"
        } else {
            "normal"
        },
        f("trim_db")
    );
    for (i, b) in c["bands"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        println!(
            "  {:>2}. {}  {:<9} {:>8.1} Hz  Q {:<6.3} {:+6.2} dB  {}",
            i + 1,
            if b["on"].as_bool() == Some(true) {
                "on "
            } else {
                "off"
            },
            b["type"].as_str().unwrap_or(""),
            b["freq"].as_f64().unwrap_or(0.0),
            b["q"].as_f64().unwrap_or(0.0),
            b["gain_db"].as_f64().unwrap_or(0.0),
            b["ch"].as_str().unwrap_or("")
        );
    }
}

pub fn run(args: &[&str], http: Http) {
    match args {
        [] | ["status"] => {
            let st = call(http, "GET", "/eq", None);
            println!(
                "Output chains are {}.  Recorder tap: {}.",
                if st["processed"].as_bool() == Some(true) {
                    "in the audio path (processed)"
                } else {
                    "not in the audio path"
                },
                st["tap"].as_str().unwrap_or("source")
            );
            for s in st["speakers"].as_array().cloned().unwrap_or_default() {
                println!(
                    "  speaker {:<40} key {:<30} chain {}",
                    s["label"].as_str().unwrap_or(""),
                    s["key"].as_str().unwrap_or(""),
                    s["chain"].as_str().unwrap_or("-")
                );
            }
            for c in st["chains"].as_array().cloned().unwrap_or_default() {
                show_chain(&c);
            }
        }
        ["show", id] => show_chain(&chain(http, id)),
        ["setup", key, rest @ ..] => {
            let st = call(http, "GET", "/eq", None);
            let sp = st["speakers"]
                .as_array()
                .and_then(|a| {
                    a.iter()
                        .find(|s| s["key"] == *key || s["name"] == *key || s["label"] == *key)
                })
                .cloned()
                .unwrap_or_else(|| {
                    die(format!("no speaker \"{key}\" is present (see: eq status)"))
                });
            let label = opt(rest, "--label")
                .map(|s| s.to_string())
                .unwrap_or_else(|| sp["label"].as_str().unwrap_or("").to_string());
            let id = opt(rest, "--id").map(|s| s.to_string()).unwrap_or_else(|| {
                let s: String = label
                    .to_lowercase()
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                    .collect();
                let s = s
                    .split('-')
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join("-");
                if s.is_empty() {
                    "chain".into()
                } else {
                    s.chars().take(20).collect()
                }
            });
            let r = call(
                http,
                "PUT",
                &format!("/eq/outputs/{}", qenc(&id)),
                Some(
                    json!({ "output": sp["key"], "label": label, "enabled": false, "bands": [], "delay_ms": 0, "invert": false, "trim_db": 0 }),
                ),
            );
            println!("set up Output chain \"{id}\" for {label}: flat, and off.");
            show_chain(&r);
        }
        ["on", id] | ["off", id] => {
            let on = args[0] == "on";
            let r = call(
                http,
                "POST",
                &format!("/eq/outputs/{}/enabled", qenc(id)),
                Some(json!({ "on": on })),
            );
            println!(
                "{id}: {}",
                if on {
                    "on (the speaker now plays through the chain; levels untouched)"
                } else {
                    "off (direct path restored)"
                }
            );
            show_chain(&r);
        }
        ["rm", id, rest @ ..] => {
            if !rest.contains(&"--yes") {
                die(format!("this deletes the settings of \"{id}\" and puts the speaker back on its direct path; add --yes to do it"));
            }
            call(http, "DELETE", &format!("/eq/outputs/{}", qenc(id)), None);
            println!("removed {id}");
        }
        ["flat", id, rest @ ..] => {
            if !rest.contains(&"--yes") {
                die(format!("this clears every band, the delay, the polarity and the trim of \"{id}\"; add --yes to do it"));
            }
            show_chain(&call(
                http,
                "POST",
                &format!("/eq/outputs/{}/flat", qenc(id)),
                Some(json!({})),
            ));
        }
        ["band", id, "add", t, hz, q, db, rest @ ..] => {
            let mut c = chain(http, id);
            let ch = opt(rest, "--ch").unwrap_or("both");
            if !["both", "left", "right"].contains(&ch) {
                die("--ch must be both, left or right");
            }
            c["bands"].as_array_mut().unwrap().push(json!({ "type": btype(t), "freq": num(hz, "frequency", 20.0, 20000.0), "q": num(q, "Q", 0.1, 30.0), "gain_db": num(db, "gain", -24.0, 12.0), "ch": ch, "on": true }));
            show_chain(&save(http, id, c));
        }
        ["band", id, "set", n, kv @ ..] if !kv.is_empty() => {
            let mut c = chain(http, id);
            let len = c["bands"].as_array().map(|a| a.len()).unwrap_or(0);
            let i = n
                .parse::<usize>()
                .ok()
                .filter(|i| *i >= 1 && *i <= len)
                .unwrap_or_else(|| die(format!("band number must be 1 to {len}")));
            for p in kv {
                let (k, v) = p
                    .split_once('=')
                    .unwrap_or_else(|| die(format!("expected key=value, got \"{p}\"")));
                let b = &mut c["bands"][i - 1];
                match k {
                    "type" => b["type"] = json!(btype(v)),
                    "freq" | "hz" => b["freq"] = json!(num(v, "frequency", 20.0, 20000.0)),
                    "q" => b["q"] = json!(num(v, "Q", 0.1, 30.0)),
                    "gain" | "db" => b["gain_db"] = json!(num(v, "gain", -24.0, 12.0)),
                    "ch" if ["both", "left", "right"].contains(&v) => b["ch"] = json!(v),
                    "on" => b["on"] = json!(onoff(v, "on=")),
                    _ => die(format!(
                        "unknown band setting \"{k}\" (type, freq, q, gain, ch, on)"
                    )),
                }
            }
            show_chain(&save(http, id, c));
        }
        ["band", id, "rm", n] => {
            let mut c = chain(http, id);
            let len = c["bands"].as_array().map(|a| a.len()).unwrap_or(0);
            let i = n
                .parse::<usize>()
                .ok()
                .filter(|i| *i >= 1 && *i <= len)
                .unwrap_or_else(|| die(format!("band number must be 1 to {len}")));
            c["bands"].as_array_mut().unwrap().remove(i - 1);
            show_chain(&save(http, id, c));
        }
        ["band", id, v @ ("on" | "off"), n] => {
            let mut c = chain(http, id);
            let len = c["bands"].as_array().map(|a| a.len()).unwrap_or(0);
            let i = n
                .parse::<usize>()
                .ok()
                .filter(|i| *i >= 1 && *i <= len)
                .unwrap_or_else(|| die(format!("band number must be 1 to {len}")));
            c["bands"][i - 1]["on"] = json!(*v == "on");
            show_chain(&save(http, id, c));
        }
        ["delay", id, ms] => {
            let mut c = chain(http, id);
            c["delay_ms"] = json!(num(ms, "delay in ms", 0.0, 500.0));
            show_chain(&save(http, id, c));
        }
        ["invert", id, v] => {
            let mut c = chain(http, id);
            c["invert"] = json!(onoff(v, "invert ID"));
            show_chain(&save(http, id, c));
        }
        ["trim", id, db] => {
            let mut c = chain(http, id);
            c["trim_db"] = json!(num(db, "trim in dB", -48.0, 6.0));
            show_chain(&save(http, id, c));
        }
        ["import", id, file, rest @ ..] => {
            let text = if *file == "-" {
                let mut s = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)
                    .unwrap_or_else(|e| die(e));
                s
            } else {
                std::fs::read_to_string(file)
                    .unwrap_or_else(|e| die(format!("cannot read {file}: {e}")))
            };
            let r = call(
                http,
                "POST",
                &format!("/eq/outputs/{}/import", qenc(id)),
                Some(json!({ "text": text, "replace": !rest.contains(&"--add") })),
            );
            println!("imported {} band(s)", r["imported"].as_u64().unwrap_or(0));
            if let Some(n) = r["preamp_note"].as_str() {
                println!("note: preamp {} dB. {n}", r["preamp_db"]);
            }
            show_chain(&r);
        }
        ["export", id, rest @ ..] => {
            let r = call(
                http,
                "GET",
                &format!("/eq/outputs/{}/export", qenc(id)),
                None,
            );
            let t = r["text"].as_str().unwrap_or("");
            match rest.first() {
                Some(f) => {
                    std::fs::write(f, t).unwrap_or_else(|e| die(format!("cannot write {f}: {e}")));
                    println!("wrote {f}");
                }
                None => print!("{t}"),
            }
        }
        ["check", id] => {
            let r = call(
                http,
                "POST",
                &format!("/eq/outputs/{}/check", qenc(id)),
                Some(json!({})),
            );
            for k in r["checks"].as_array().cloned().unwrap_or_default() {
                println!(
                    "  {} {}  {}",
                    if k["ok"].as_bool() == Some(true) {
                        "ok  "
                    } else {
                        "FAIL"
                    },
                    k["name"].as_str().unwrap_or(""),
                    k["detail"].as_str().unwrap_or("")
                );
            }
            if r["ok"].as_bool() != Some(true) {
                die(if r["enabled"].as_bool() == Some(false) {
                    "the chain is off (nothing is in the audio path)".to_string()
                } else {
                    "one or more checks failed".to_string()
                });
            }
            println!("all checks passed");
        }
        ["tap"] => println!(
            "{}",
            call(http, "GET", "/eq", None)["tap"]
                .as_str()
                .unwrap_or("source")
        ),
        ["tap", t @ ("source" | "heard")] => {
            call(http, "PUT", "/eq/tap", Some(json!({ "tap": t })));
            println!(
                "takes record {}",
                if *t == "heard" {
                    "after the Output chain (what you hear)"
                } else {
                    "before the Output chain (the player's own audio)"
                }
            );
        }
        ["mic"] => {
            let m = call(http, "GET", "/eq/mic", None);
            println!(
                "UMIK-1: {}",
                if m["umik_present"].as_bool() == Some(true) {
                    "found"
                } else {
                    "not found"
                }
            );
            for x in m["mics"].as_array().cloned().unwrap_or_default() {
                println!(
                    "  {}  {}{}",
                    x["name"].as_str().unwrap_or(""),
                    x["label"].as_str().unwrap_or(""),
                    if x["umik"].as_bool() == Some(true) {
                        "  (UMIK)"
                    } else {
                        ""
                    }
                );
            }
            println!(
                "calibration files: {}",
                m["calibrations"].as_array().map(|a| a.len()).unwrap_or(0)
            );
        }
        ["cal"] | ["cal", "list"] => {
            for c in call(http, "GET", "/eq/mic", None)["calibrations"]
                .as_array()
                .cloned()
                .unwrap_or_default()
            {
                println!(
                    "{}  serial {}  {}  {} points  {}-{} Hz",
                    c["id"].as_str().unwrap_or(""),
                    c["serial"].as_str().unwrap_or("?"),
                    c["orientation"].as_str().unwrap_or(""),
                    c["points"],
                    c["lo_hz"],
                    c["hi_hz"]
                );
            }
        }
        ["cal", "import", file, rest @ ..] => {
            let text = std::fs::read_to_string(file)
                .unwrap_or_else(|e| die(format!("cannot read {file}: {e}")));
            let angle = match opt(rest, "--angle").unwrap_or("0") {
                "0" | "0deg" => "0deg",
                "90" | "90deg" => "90deg",
                _ => die("--angle must be 0 or 90"),
            };
            let r = call(
                http,
                "POST",
                "/eq/calibration",
                Some(json!({ "text": text, "orientation": angle })),
            );
            println!(
                "imported calibration {} (serial {}, {} points)",
                r["id"].as_str().unwrap_or(""),
                r["serial"].as_str().unwrap_or("?"),
                r["points"]
            );
        }
        ["cal", "fetch", serial] => {
            let sn: String = serial.chars().filter(|c| !matches!(c, '-' | ' ')).collect();
            if sn.len() != 7 || !sn.bytes().all(|b| b.is_ascii_digit()) {
                die(format!(
                    "a UMIK-1 serial number is 7 digits, like 722-1506 (got \"{serial}\")"
                ));
            }
            println!(
                "downloading the 0° and 90° calibration files for {}-{} from miniDSP",
                &sn[..3],
                &sn[3..]
            );
            let r = call(
                http,
                "POST",
                "/eq/calibration/fetch",
                Some(json!({ "serial": sn })),
            );
            for c in r["imported"].as_array().cloned().unwrap_or_default() {
                let sens = c["sens_db"]
                    .as_f64()
                    .map(|v| format!("{v:+.3} dB"))
                    .unwrap_or_else(|| "?".into());
                println!(
                    "imported calibration {}  ({}, sensitivity {}, {} points, {}-{} Hz)",
                    c["id"].as_str().unwrap_or(""),
                    c["orientation"].as_str().unwrap_or(""),
                    sens,
                    c["points"],
                    c["lo_hz"],
                    c["hi_hz"]
                );
            }
            for w in r["warnings"].as_array().cloned().unwrap_or_default() {
                println!("note: {}", w.as_str().unwrap_or(""));
            }
        }
        ["cal", "show", id, rest @ ..] => {
            let c = call(http, "GET", &format!("/eq/calibration/{}", qenc(id)), None);
            if rest.contains(&"--json") {
                println!("{}", serde_json::to_string_pretty(&c).unwrap_or_default());
            } else {
                let f = |k: &str| c[k].as_f64().unwrap_or(f64::NAN);
                println!("{}", c["id"].as_str().unwrap_or(""));
                println!(
                    "  serial       {}",
                    c["serial"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("(not in the file)")
                );
                println!(
                    "  angle        {}",
                    if c["angle"] == 90 {
                        "90° (mic pointing at the ceiling)"
                    } else {
                        "0° (mic pointing at the speaker)"
                    }
                );
                println!(
                    "  sensitivity  {}",
                    c["sensitivity_db"]
                        .as_f64()
                        .map(|v| format!("{v:+.3} dB"))
                        .unwrap_or_else(|| "(not in the file)".into())
                );
                println!(
                    "  range        {} Hz to {} Hz, {} points",
                    f("min_hz"),
                    f("max_hz"),
                    c["point_count"]
                );
                println!(
                    "  correction   {:+.2} dB to {:+.2} dB",
                    f("min_db"),
                    f("max_db")
                );
                for h in c["header"].as_array().cloned().unwrap_or_default() {
                    println!("  header       {}", h.as_str().unwrap_or(""));
                }
                if rest.contains(&"--points") {
                    println!("  {:>12}  {:>13}", "frequency_hz", "correction_db");
                    for p in c["points"].as_array().cloned().unwrap_or_default() {
                        println!(
                            "  {:>12}  {:>+13.3}",
                            p[0].as_f64().unwrap_or(0.0),
                            p[1].as_f64().unwrap_or(0.0)
                        );
                    }
                } else {
                    println!("  (--points for the full table, --json for everything)");
                }
            }
        }
        ["cal", "rm", id] => {
            call(
                http,
                "DELETE",
                &format!("/eq/calibration/{}", qenc(id)),
                None,
            );
            println!("removed calibration {id}");
        }
        ["measure", out, ch, rest @ ..] => {
            if !rest.contains(&"--yes") {
                die("this plays a sweep (about 11 s) on the speaker at the volume it is set to now; nothing here changes that volume. Stop music, set the volume the way you want, then add --yes");
            }
            if !["left", "right", "both"].contains(ch) {
                die("channel must be left, right or both");
            }
            let level = opt(rest, "--level").map(|v| num(v, "level", -50.0, -12.0));
            let st = call(http, "GET", "/eq", None);
            // A speaker key or label is accepted as well as a chain id or a sink name.
            let output = st["speakers"]
                .as_array()
                .and_then(|a| {
                    a.iter()
                        .find(|s| (s["key"] == *out || s["label"] == *out) && s["chain"].is_null())
                })
                .and_then(|s| s["name"].as_str())
                .unwrap_or(out)
                .to_string();
            let body = json!({ "output": output, "channel": ch, "mic": opt(rest, "--mic").unwrap_or(""), "calibration": opt(rest, "--cal").unwrap_or(""), "label": opt(rest, "--label").unwrap_or(""),
                "position": opt(rest, "--position").unwrap_or(""), "level_dbfs": level, "through_chain": rest.contains(&"--through-chain"), "confirm": true });
            call(http, "POST", "/eq/measure", Some(body));
            println!("measuring…");
            loop {
                std::thread::sleep(std::time::Duration::from_millis(1000));
                let j = call(http, "GET", "/eq/measure", None);
                match j["state"].as_str().unwrap_or("") {
                    "running" => {}
                    "done" => {
                        let id = j["result"].as_str().unwrap_or("");
                        let m = call(http, "GET", &format!("/eq/measurements/{}", qenc(id)), None);
                        println!(
                            "saved measurement {id}: peak {:.1} dBFS, SNR {:.0} dB, {}",
                            m["mic_peak_dbfs"].as_f64().unwrap_or(0.0),
                            m["snr_db"].as_f64().unwrap_or(0.0),
                            if m["calibration"].is_null() {
                                "uncalibrated"
                            } else {
                                "calibrated"
                            }
                        );
                        for w in m["warnings"].as_array().cloned().unwrap_or_default() {
                            println!("  warning: {}", w.as_str().unwrap_or(""));
                        }
                        break;
                    }
                    "cancelled" => die("cancelled"),
                    _ => die(j["error"].as_str().unwrap_or("the measurement stopped")),
                }
            }
        }
        ["measurements"] | ["measurements", "list"] => {
            for m in call(http, "GET", "/eq/measurements", None)["measurements"]
                .as_array()
                .cloned()
                .unwrap_or_default()
            {
                println!(
                    "{}  {}  {}  {} {}{}",
                    m["id"].as_str().unwrap_or(""),
                    m["created"].as_str().unwrap_or(""),
                    m["label"].as_str().unwrap_or(""),
                    if m["calibration"].is_null() {
                        "uncalibrated"
                    } else {
                        "calibrated"
                    },
                    m["position"].as_str().unwrap_or(""),
                    if m["through_chain"].as_bool() == Some(true) {
                        "  (through the chain)"
                    } else {
                        ""
                    }
                );
            }
        }
        ["measurements", "show", id] => {
            let m = call(http, "GET", &format!("/eq/measurements/{}", qenc(id)), None);
            let (f, d) = (
                m["freq"].as_array().cloned().unwrap_or_default(),
                m["db"].as_array().cloned().unwrap_or_default(),
            );
            println!(
                "# {} {}: freq_hz, db",
                m["label"].as_str().unwrap_or(""),
                m["created"].as_str().unwrap_or("")
            );
            for (a, b) in f.iter().zip(d.iter()) {
                println!(
                    "{:.1} {:.2}",
                    a.as_f64().unwrap_or(0.0),
                    b.as_f64().unwrap_or(0.0)
                );
            }
        }
        ["measurements", "rm", id] => {
            call(
                http,
                "DELETE",
                &format!("/eq/measurements/{}", qenc(id)),
                None,
            );
            println!("removed measurement {id}");
        }
        _ => die(format!("usage: {}", USAGE)),
    }
}
