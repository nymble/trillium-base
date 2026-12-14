// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! A live copy of the PipeWire object graph, kept by one long-running `pw-dump --monitor`.
//!
//! Before this, the music-output loop ran a full `pw-dump` every 2 s (about 30 ms of CPU each,
//! plus a client connecting to PipeWire's main thread every time), the Signals page ran
//! more, and bit-perfect mode another every 10 s. Now one monitor process streams changes;
//! readers take a snapshot from memory and the music-output loop wakes only when something in
//! the graph changed. If the monitor is not running, `dump()` falls back to a one-shot
//! `pw-dump` so callers never see an empty graph.

use std::collections::BTreeMap;
use std::io::BufReader;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

/// A full re-read now and then, in case an update was ever merged wrongly.
const RESYNC: Duration = Duration::from_secs(300);

struct Live {
    objs: Mutex<BTreeMap<u64, Value>>,
    ready: AtomicBool,
    gen: Mutex<u64>,
    cv: Condvar,
}

static LIVE: OnceLock<Live> = OnceLock::new();

fn live() -> &'static Live {
    LIVE.get_or_init(|| Live {
        objs: Mutex::new(BTreeMap::new()),
        ready: AtomicBool::new(false),
        gen: Mutex::new(0),
        cv: Condvar::new(),
    })
}

/// Object types whose changes matter to the console (clients come and go with every
/// `pw-*` tool run and are not interesting).
fn relevant(ty: &str) -> bool {
    matches!(
        ty,
        "PipeWire:Interface:Node"
            | "PipeWire:Interface:Port"
            | "PipeWire:Interface:Link"
            | "PipeWire:Interface:Device"
            | "PipeWire:Interface:Metadata"
    )
}

/// Merge one monitor update into the map. Returns true when a relevant object changed.
pub fn apply_update(map: &mut BTreeMap<u64, Value>, u: &Value) -> bool {
    let Some(id) = u["id"].as_u64() else {
        return false;
    };
    if u.get("info").is_some_and(|i| i.is_null()) && u.get("metadata").is_none() {
        return map
            .remove(&id)
            .map(|o| relevant(o["type"].as_str().unwrap_or("")))
            .unwrap_or(false);
    }
    let e = map
        .entry(id)
        .or_insert_with(|| Value::Object(Default::default()));
    if let (Some(dst), Some(src)) = (e.as_object_mut(), u.as_object()) {
        for (k, v) in src {
            if k == "info" {
                let di = dst
                    .entry("info")
                    .or_insert_with(|| Value::Object(Default::default()));
                match (di.as_object_mut(), v.as_object()) {
                    (Some(di), Some(si)) => {
                        for (ik, iv) in si {
                            if ik == "params" {
                                let dp = di
                                    .entry("params")
                                    .or_insert_with(|| Value::Object(Default::default()));
                                match (dp.as_object_mut(), iv.as_object()) {
                                    (Some(dp), Some(sp)) => {
                                        for (pk, pv) in sp {
                                            dp.insert(pk.clone(), pv.clone());
                                        }
                                    }
                                    _ => *dp = iv.clone(),
                                }
                            } else {
                                di.insert(ik.clone(), iv.clone());
                            }
                        }
                    }
                    _ => *di = v.clone(),
                }
            } else {
                dst.insert(k.clone(), v.clone());
            }
        }
    }
    relevant(e["type"].as_str().unwrap_or(""))
}

fn bump() {
    let l = live();
    *l.gen.lock().unwrap() += 1;
    l.cv.notify_all();
}

fn one_shot() -> Option<Value> {
    let o = Command::new("timeout")
        .args(["3", "pw-dump"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !o.status.success() {
        return None;
    }
    serde_json::from_slice(&o.stdout).ok()
}

fn replace_all(v: &Value) {
    let mut m = BTreeMap::new();
    for o in v.as_array().into_iter().flatten() {
        if let Some(id) = o["id"].as_u64() {
            m.insert(id, o.clone());
        }
    }
    *live().objs.lock().unwrap() = m;
}

/// Start the monitor thread (once).
pub fn start() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) || std::env::var_os("TBASE_DEMO_PWDUMP").is_some() {
        return;
    }
    std::thread::Builder::new()
        .name("pw-graph".into())
        .spawn(|| {
            unsafe {
                let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
                libc::setpriority(libc::PRIO_PROCESS, tid, 10);
            }
            loop {
                run_monitor();
                live().ready.store(false, Ordering::SeqCst);
                bump();
                std::thread::sleep(Duration::from_secs(2));
            }
        })
        .ok();
    std::thread::Builder::new()
        .name("pw-graph-resync".into())
        .spawn(|| loop {
            std::thread::sleep(RESYNC);
            if live().ready.load(Ordering::SeqCst) {
                if let Some(v) = one_shot() {
                    replace_all(&v);
                    bump();
                }
            }
        })
        .ok();
}

fn run_monitor() {
    let Ok(mut child) = Command::new("pw-dump")
        .args(["--monitor", "--no-colors"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    let Some(out) = child.stdout.take() else {
        let _ = child.kill();
        return;
    };
    let mut first = true;
    let stream = serde_json::Deserializer::from_reader(BufReader::with_capacity(1 << 16, out))
        .into_iter::<Value>();
    for v in stream {
        let Ok(v) = v else { break };
        let Some(arr) = v.as_array() else { continue };
        let changed = {
            let mut m = live().objs.lock().unwrap();
            if first {
                m.clear();
            }
            let mut c = first;
            for u in arr {
                c |= apply_update(&mut m, u);
            }
            c
        };
        if first {
            first = false;
            live().ready.store(true, Ordering::SeqCst);
        }
        if changed {
            bump();
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// The graph as a `pw-dump` array, from memory when the monitor runs.
pub fn snapshot() -> Option<Value> {
    let l = live();
    if !l.ready.load(Ordering::SeqCst) {
        return None;
    }
    let m = l.objs.lock().unwrap();
    Some(Value::Array(m.values().cloned().collect()))
}

/// The graph, from memory, else from a one-shot `pw-dump`.
pub fn dump() -> Option<Value> {
    snapshot().or_else(one_shot)
}

/// True when readers get the live copy (not a one-shot dump).
pub fn is_live() -> bool {
    live().ready.load(Ordering::SeqCst)
}

/// Whether a USB capture node (`alsa_input.usb-*`) has a link, i.e. runs in a graph.
/// None when the live graph is not available.
pub fn usb_capture_linked() -> Option<bool> {
    static CACHE: Mutex<(u64, bool)> = Mutex::new((u64::MAX, false));
    let l = live();
    if !l.ready.load(Ordering::SeqCst) {
        return None;
    }
    let gen = generation();
    if let Ok(c) = CACHE.lock() {
        if c.0 == gen {
            return Some(c.1);
        }
    }
    let v = usb_capture_in(l.objs.lock().unwrap().values());
    *CACHE.lock().unwrap() = (gen, v);
    Some(v)
}

pub fn usb_capture_in<'a>(objs: impl Iterator<Item = &'a Value> + Clone) -> bool {
    let nodes: Vec<u64> = objs
        .clone()
        .filter(|o| o["type"] == "PipeWire:Interface:Node")
        .filter(|o| {
            o["info"]["props"]["node.name"]
                .as_str()
                .is_some_and(|n| n.starts_with("alsa_input.usb-"))
        })
        .filter_map(|o| o["id"].as_u64())
        .collect();
    if nodes.is_empty() {
        return false;
    }
    objs.filter(|o| o["type"] == "PipeWire:Interface:Link")
        .any(|o| {
            let i = &o["info"];
            [&i["output-node-id"], &i["input-node-id"]]
                .iter()
                .any(|x| x.as_u64().is_some_and(|n| nodes.contains(&n)))
        })
}

/// Counter that grows every time something relevant in the graph changed.
pub fn generation() -> u64 {
    *live().gen.lock().unwrap()
}

/// Block until the generation passes `since` or `timeout` elapses; returns the generation.
pub fn wait_change(since: u64, timeout: Duration) -> u64 {
    let l = live();
    let end = Instant::now() + timeout;
    let mut g = l.gen.lock().unwrap();
    while *g <= since {
        let now = Instant::now();
        if now >= end {
            break;
        }
        g = l.cv.wait_timeout(g, end - now).unwrap().0;
    }
    *g
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn merges_updates_and_removals() {
        let mut m = BTreeMap::new();
        assert!(apply_update(
            &mut m,
            &json!({"id": 5, "type": "PipeWire:Interface:Node", "info": {"state": "idle", "props": {"node.name": "a"}, "params": {"Props": [{"volume": 1.0}], "Format": []}}})
        ));
        assert!(apply_update(
            &mut m,
            &json!({"id": 5, "info": {"change-mask": ["state"], "state": "running"}})
        ));
        assert_eq!(m[&5]["info"]["state"], "running");
        assert_eq!(m[&5]["info"]["props"]["node.name"], "a", "props kept");
        assert!(apply_update(
            &mut m,
            &json!({"id": 5, "info": {"change-mask": ["params"], "params": {"Props": [{"volume": 0.5}]}}})
        ));
        assert_eq!(m[&5]["info"]["params"]["Props"][0]["volume"], 0.5);
        assert!(
            m[&5]["info"]["params"].get("Format").is_some(),
            "other params kept"
        );
        assert!(
            !apply_update(
                &mut m,
                &json!({"id": 9, "type": "PipeWire:Interface:Client", "info": {"props": {}}})
            ),
            "clients are not relevant"
        );
        assert!(!apply_update(&mut m, &json!({"id": 9, "info": null})));
        assert!(apply_update(&mut m, &json!({"id": 5, "info": null})));
        assert!(m.is_empty());
    }

    #[test]
    fn usb_capture_link() {
        let v = json!([
            {"id": 1, "type": "PipeWire:Interface:Node", "info": {"props": {"node.name": "alsa_input.usb-Blue_Yeti_Nano-00.analog-stereo"}}},
            {"id": 2, "type": "PipeWire:Interface:Node", "info": {"props": {"node.name": "alsa_output.platform-x"}}},
            {"id": 3, "type": "PipeWire:Interface:Link", "info": {"output-node-id": 9, "input-node-id": 2}}
        ]);
        let a = v.as_array().unwrap();
        assert!(!usb_capture_in(a.iter()));
        let mut b = a.clone();
        b.push(json!({"id": 4, "type": "PipeWire:Interface:Link", "info": {"output-node-id": 1, "input-node-id": 7}}));
        assert!(usb_capture_in(b.iter()));
    }
}
