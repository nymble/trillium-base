// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! tbasectl: local command line for the Trillium Base service (also installed as
//! `trillium-base`, a symlink to this binary).
//!
//! ```text
//! tbasectl pair [--rotate]      show (or replace) the pairing token and console URLs
//! tbasectl pair --qr            one-time pairing code (5 min, single use) as a QR code + URL
//! tbasectl pair --status | --cancel   pairing-code state (never the code) | withdraw it
//! tbasectl status               engine and machine status
//! tbasectl system drives [--json]   system disks: boot source, bootloader, NVMe link and health (docs/system-drive.md)
//! tbasectl system install DRIVE_ID | --status | --cancel | --restart   install the system on an NVMe drive (A/B)
//! tbasectl system update [status | check | apply | try]   A/B system update from the update inbox (docs/system-updates.md)
//! tbasectl note NOTE [VEL] [SECONDS]   play a test note through the console port
//! tbasectl gain DB              set the master level (capped at -6 dBFS)
//! tbasectl run on|off           fade the synth in or out
//! tbasectl panic                all sound off
//! tbasectl scenes | load NAME | save NAME
//! tbasectl record on|off
//! tbasectl record on --allow-missing   start even when an armed input is not attached
//! tbasectl record ready                 armed inputs and whether each is attached
//! tbasectl audio restart-devices|recovery   restart WirePlumber / show the last result
//! tbasectl devices show [KEY]   Trillium Zero sensors (present / not fitted / running), note path, settings
//! tbasectl measure strike [--rehearse]   one strike: Zero note-on, synth onset, acoustic onset (JSON result)
//! tbasectl apps [list | show ID | validate FILE | enable ID | disable ID]   app manifests
//! tbasectl zero [show | schema | presets | preset ID | set NAME=VALUE... | action A | export | import FILE | save-preset NAME | auto on|off] [--key KEY]
//! tbasectl firmware [list | images | backups | fetch [--release|--file F] | inspect FILE | flash [IMAGE|latest] [--dry-run|--yes] | restore [BACKUP] [--dry-run|--yes] | job] [--json]
//! tbasectl net [status | show | ptp | mode [airplay|multi-device] | discover | off | set FILE|-]   network audio and unit mode
//! tbasectl storage [list | add | eject | attach | check | repair | rename | set | forget | ignore]   drives (docs/storage.md)
//! tbasectl update [status | check | apply | rollback | auto] [--source URL [--allow-http]]   signed app updates (docs/updates.md)
//! tbasectl eq [status | show ID | setup SPEAKER | on|off ID | band ID add|set|rm ... | delay|invert|trim ID V | import|export ID | check ID | tap | mic | cal | measure ... | measurements]   Output chain and speaker measurement (docs/eq.md)
//! tbasectl music [status | scan | sources | albums | search TEXT | play KIND ID | queue | pause | next | vol N ...]
//! ```

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;

#[path = "../apps_cli.rs"]
mod apps_cli;
#[path = "../console_account.rs"]
mod console_account;
#[path = "../drivetest_cli.rs"]
mod drivetest_cli;
#[path = "../enroll.rs"]
mod enroll;
#[path = "../eq_cli.rs"]
mod eq_cli;
#[path = "../firstrun_cli.rs"]
mod firstrun_cli;
#[path = "../flash.rs"]
mod flash;
#[path = "../music_cli.rs"]
mod music_cli;
#[path = "../net.rs"]
mod net;
#[path = "../storage_cli.rs"]
mod storage_cli;
#[path = "../update_cli.rs"]
mod update_cli;

const PORT: u16 = 8410;

fn config_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into())).join(".config")
        });
    tbase_core::legacy::migrate_dir(&base); // an old pilab config directory moves across once
    base.join(tbase_core::legacy::DIR)
}

fn token() -> String {
    static LIVE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    if let Some(t) = LIVE.get_or_init(console_account::token) {
        return t.clone();
    }
    std::fs::read_to_string(config_dir().join("console-token"))
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| {
            eprintln!(
                "no pairing token yet: start the service first (systemctl --user start tbased)"
            );
            std::process::exit(1)
        })
}

fn port() -> u16 {
    tbase_core::legacy::env("TBASE_PORT")
        .and_then(|p| p.parse().ok())
        .unwrap_or(PORT)
}

fn http(method: &str, path: &str, body: Option<String>) -> Result<String, String> {
    http_timeout(method, path, body, 10)
}

fn http_timeout(
    method: &str,
    path: &str,
    body: Option<String>,
    secs: u64,
) -> Result<String, String> {
    let mut s = TcpStream::connect(("127.0.0.1", port()))
        .map_err(|e| format!("cannot reach tbased on port {}: {e}", port()))?;
    s.set_read_timeout(Some(Duration::from_secs(secs))).ok();
    let body = body.unwrap_or_default();
    let req = format!(
        "{method} /api/v1{path} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        token(),
        body.len()
    );
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut resp = String::new();
    s.read_to_string(&mut resp).map_err(|e| e.to_string())?;
    let (head, rest) = resp.split_once("\r\n\r\n").unwrap_or((&resp, ""));
    let code: u16 = head
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    let body = if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        dechunk(rest)
    } else {
        rest.to_string()
    };
    if (200..300).contains(&code) {
        Ok(body)
    } else {
        Err(format!("HTTP {code}: {body}"))
    }
}

fn dechunk(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((len, tail)) = rest.split_once("\r\n") {
        let n = usize::from_str_radix(len.trim(), 16).unwrap_or(0);
        if n == 0 || tail.len() < n {
            break;
        }
        out.push_str(&tail[..n]);
        rest = tail[n..].trim_start_matches("\r\n");
    }
    out
}

fn addrs() -> Vec<String> {
    std::process::Command::new("hostname")
        .arg("-I")
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .split_whitespace()
                .filter(|a| !a.contains(':'))
                .map(|s| s.to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// Shows a fresh one-time pairing code (always a new one; the old one stops working) as a
/// QR code pointing at the console. Same store and rules as the console's Settings page
/// (src/enroll.rs, docs/enrollment.md). The token itself is never shown.
fn pair_qr() {
    let store = enroll::Store::new(config_dir().join("pair-code"));
    let issued = match store.issue(enroll::IssueMode::Rotate, enroll::now_secs()) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("could not create a pairing code: {e}");
            std::process::exit(1);
        }
    };
    let shown = enroll::display(&issued.code);
    let url = format!("http://{}.local:{}/#pair={shown}", hostname(), port());
    match qr_for_terminal(&url, terminal_rows()) {
        Some(q) => println!("{q}"),
        None => println!("(install qrencode to show a scannable QR code here)\n"),
    }
    println!("Scan with a phone camera, or open:\n\n    {url}\n");
    println!("Or type the code into the console's pairing box:  {shown}");
    println!(
        "Valid for {} minutes, works once. A new `pair --qr` replaces it; `pair --cancel` withdraws it.",
        enroll::TTL_SECS / 60
    );
}

/// Rows of the terminal on stdout (0 when it is not a terminal).
fn terminal_rows() -> u16 {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    // SAFETY: TIOCGWINSZ fills a winsize; fd 1 is ours.
    if unsafe { libc::ioctl(1, libc::TIOCGWINSZ, &mut ws) } == 0 {
        ws.ws_row
    } else {
        0
    }
}

/// The QR code as text for this terminal. Phone cameras read it far more reliably with big
/// square modules (two full cells per module, `-t ANSI`) and the standard 4-module quiet
/// zone, so that is used whenever it fits with the text below it; a small screen gets the
/// half-height form. Both draw dark modules on a light background.
fn qr_for_terminal(url: &str, rows: u16) -> Option<String> {
    let run = |kind: &str| {
        std::process::Command::new("qrencode")
            .args(["-t", kind, "-m", "4", url])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    let big = run("ANSI")?;
    if qr_fits(big.lines().count(), rows) {
        return Some(big);
    }
    run("ansiutf8").or(Some(big))
}

/// Text printed under the QR code takes 8 lines.
fn qr_fits(qr_lines: usize, rows: u16) -> bool {
    rows == 0 || qr_lines + 8 <= rows as usize
}

/// `pair --status`: the enrollment state, never the code.
fn pair_status() {
    let store = enroll::Store::new(config_dir().join("pair-code"));
    let now = enroll::now_secs();
    match store.status(now) {
        Ok(enroll::Phase::Idle) => println!("No pairing code is active."),
        Ok(enroll::Phase::Pending { expires, fails }) => println!(
            "A pairing code is active: {} s left, {fails} wrong attempt(s) so far.",
            expires.saturating_sub(now)
        ),
        Err(e) => {
            eprintln!("pairing state: {e}");
            std::process::exit(1);
        }
    }
}

/// `pair --cancel`: withdraw the active code.
fn pair_cancel() {
    let store = enroll::Store::new(config_dir().join("pair-code"));
    match store.cancel(enroll::now_secs()) {
        Ok(true) => println!("Pairing code withdrawn."),
        Ok(false) => println!("No pairing code was active."),
        Err(e) => {
            eprintln!("pairing state: {e}");
            std::process::exit(1);
        }
    }
}

fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "pilab".into())
}

fn out(r: Result<String, String>) {
    match r {
        Ok(b) => println!("{b}"),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}

/// `trillium-base system drives`: the read-only system drive report. SMART can take a few
/// seconds per drive, so this waits longer than other calls.
fn system_drives(as_json: bool) {
    let body = match http_timeout("GET", "/system/drives", None, 90) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    if as_json {
        println!("{body}");
        return;
    }
    match serde_json::from_str::<tbase_system::SystemReport>(&body) {
        Ok(r) => print!("{}", tbase_system::text::summary(&r)),
        Err(e) => {
            eprintln!("unexpected answer from the console ({e}): {body}");
            std::process::exit(1);
        }
    }
}

fn json_or_die(r: Result<String, String>) -> serde_json::Value {
    let b = r.unwrap_or_else(|e| die(e));
    serde_json::from_str(&b).unwrap_or_else(|e| die(format!("unexpected answer ({e}): {b}")))
}

/// `trillium-base system install DRIVE_ID`: show the plan, confirm (type ERASE when the drive is
/// not blank), arm, then follow progress. The install itself starts only after the unit's power
/// button is pressed (docs/system-drive.md).
fn system_install(id: &str) {
    let body = serde_json::json!({ "drive_id": id }).to_string();
    let v = json_or_die(http_timeout("POST", "/system/install/plan", Some(body), 90));
    let p = &v["plan"];
    let gib = |b: u64| format!("{:.1} GiB", b as f64 / (1u64 << 30) as f64);
    println!(
        "Install the system on {} ({}, {})",
        p["model"].as_str().unwrap_or(""),
        p["drive_name"].as_str().unwrap_or(""),
        gib(p["size_bytes"].as_u64().unwrap_or(0))
    );
    for x in p["partitions"].as_array().into_iter().flatten() {
        println!(
            "  p{} {:<12} {:<5} {:>10}  {}",
            x["number"],
            x["label"].as_str().unwrap_or(""),
            x["fs"].as_str().unwrap_or(""),
            gib(x["size_sectors"].as_u64().unwrap_or(0) * 512),
            x["purpose"].as_str().unwrap_or("")
        );
    }
    let erases: Vec<&str> = p["erases"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str())
        .collect();
    for c in p["boot_changes"].as_array().into_iter().flatten() {
        println!("Start-up change: {}", c.as_str().unwrap_or(""));
    }
    let mut line = String::new();
    if erases.is_empty() {
        println!("The drive is blank; nothing is erased. Continue? [y/N]");
        let _ = std::io::stdin().read_line(&mut line);
        if !matches!(line.trim(), "y" | "Y" | "yes") {
            die("nothing done");
        }
    } else {
        println!("Everything on the drive is erased:");
        for e in &erases {
            println!("  {e}");
        }
        println!("Type ERASE to continue:");
        let _ = std::io::stdin().read_line(&mut line);
        if line.trim() != "ERASE" {
            die("nothing done");
        }
    }
    let body = serde_json::json!({
        "drive_id": id,
        "plan_hash": p["hash"],
        "erase_confirmed": !erases.is_empty(),
    })
    .to_string();
    json_or_die(http_timeout("POST", "/system/install/arm", Some(body), 90));
    system_install_watch(true);
}

/// `trillium-base system update status`.
fn system_update_status() {
    let v = json_or_die(http_timeout("GET", "/system/update/status", None, 30));
    println!(
        "Running {} in slot {}",
        v["running_version"].as_str().unwrap_or("?"),
        v["running_slot"].as_str().unwrap_or("- (no A/B layout)")
    );
    let st = &v["status"];
    if st.is_null() {
        println!("No system update yet.");
        return;
    }
    println!(
        "Update {} to slot {}: {}{}",
        st["version"].as_str().unwrap_or(""),
        st["to_slot"].as_str().unwrap_or(""),
        st["state"].as_str().unwrap_or(""),
        st["error"]
            .as_str()
            .filter(|e| !e.is_empty())
            .map(|e| format!(" ({e})"))
            .unwrap_or_default()
    );
    for x in st["steps"].as_array().into_iter().flatten() {
        println!(
            "  [{:<7}] {}",
            x["state"].as_str().unwrap_or(""),
            x["name"].as_str().unwrap_or("")
        );
    }
}

/// `trillium-base system update check|apply`: verify the release in the inbox; with `apply`,
/// write it into the idle slot and follow progress.
fn system_update_check(allow_downgrade: bool, apply: bool) {
    let body = serde_json::json!({ "allow_downgrade": allow_downgrade }).to_string();
    let v = json_or_die(http_timeout(
        "POST",
        "/system/update/check",
        Some(body),
        300,
    ));
    let m = &v["manifest"];
    let st = &v["status"];
    println!(
        "Release {} (signed, image checked). Running {}; it would go into slot {}.",
        m["version"].as_str().unwrap_or(""),
        st["running_version"].as_str().unwrap_or(""),
        st["to_slot"].as_str().unwrap_or("")
    );
    if let Some(n) = m["notes"].as_str().filter(|n| !n.is_empty()) {
        println!("{n}");
    }
    if !apply {
        println!("Write it with: trillium-base system update apply");
        return;
    }
    let body = serde_json::json!({
        "version": m["version"],
        "sha256": m["image"]["sha256"],
        "allow_downgrade": allow_downgrade,
    })
    .to_string();
    json_or_die(http_timeout(
        "POST",
        "/system/update/apply",
        Some(body),
        300,
    ));
    loop {
        std::thread::sleep(Duration::from_secs(3));
        let v = json_or_die(http_timeout("GET", "/system/update/status", None, 30));
        match v["status"]["state"].as_str().unwrap_or("") {
            "writing" => continue,
            "written" => {
                println!("Written. Try it (one restart; the old slot comes back if it fails): trillium-base system update try");
                return;
            }
            _ => {
                system_update_status();
                std::process::exit(1);
            }
        }
    }
}

/// Print install progress until it settles (or once, without `follow`).
fn system_install_watch(follow: bool) {
    let mut last = String::new();
    loop {
        let v = json_or_die(http_timeout("GET", "/system/install/status", None, 30));
        let st = &v["status"];
        if st.is_null() {
            println!("No install has been started.");
            return;
        }
        let state = st["state"].as_str().unwrap_or("").to_string();
        let mut text = match state.as_str() {
            "waiting_for_button" => "Press the power button on the unit once.".to_string(),
            "running" => "Installing; keep the unit powered.".to_string(),
            "done" => "Installed. Restart with: trillium-base system install --restart".to_string(),
            "failed" => format!("Stopped: {}", st["error"].as_str().unwrap_or("")),
            "expired" => "No button press in time; nothing was changed.".to_string(),
            "cancelled" => "Cancelled; nothing was changed.".to_string(),
            s => s.to_string(),
        };
        for x in st["steps"].as_array().into_iter().flatten() {
            let mark = match x["state"].as_str() {
                Some("done") => "done",
                Some("running") => "....",
                Some("failed") => "FAIL",
                _ => "    ",
            };
            text.push_str(&format!(
                "\n  [{mark}] {}",
                x["name"].as_str().unwrap_or("")
            ));
        }
        if text != last {
            println!("{text}");
            last = text;
        }
        if !follow || !matches!(state.as_str(), "waiting_for_button" | "running") {
            if state == "failed" {
                std::process::exit(1);
            }
            return;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn main() {
    // Exit quietly when piped into head and the like, instead of panicking on EPIPE.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    console_account::run_there_if_needed(&args);
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    match a.as_slice() {
        ["pair", rest @ ..] if rest.contains(&"--qr") => pair_qr(),
        ["pair", rest @ ..] if rest.contains(&"--status") => pair_status(),
        ["pair", rest @ ..] if rest.contains(&"--cancel") => pair_cancel(),
        ["pair", rest @ ..] => {
            let path = config_dir().join("console-token");
            if rest.contains(&"--rotate") {
                let mut buf = [0u8; 24];
                std::fs::File::open("/dev/urandom")
                    .and_then(|mut f| f.read_exact(&mut buf))
                    .expect("urandom");
                let mut t: String = buf.iter().map(|b| format!("{b:02x}")).collect();
                enroll::wipe(&mut buf);
                t.push('\n');
                enroll::atomic_write(&path, t.as_bytes(), 0o600).expect("write token");
                // SAFETY: overwritten with zero bytes, which keeps the string valid UTF-8.
                enroll::wipe(unsafe { t.as_bytes_mut() });
                println!("New token written; paired browsers must re-enter it (tbased picks it up within 2 s).");
            }
            let t = token();
            println!("Pairing token (keep it private; type it into the console once per browser):\n\n    {t}\n");
            println!("Console:");
            println!("    http://{}.local:{}/", hostname(), port());
            for ip in addrs() {
                println!("    http://{ip}:{}/", port());
            }
        }
        ["status"] => out(http("GET", "/status", None)),
        ["system"] => out(http("GET", "/system", None)),
        ["system", "drives", rest @ ..] => system_drives(rest.contains(&"--json")),
        ["system", "install", "--status"] => system_install_watch(false),
        ["system", "install", "--cancel"] => {
            out(http("POST", "/system/install/cancel", Some("{}".into())))
        }
        ["system", "install", "--restart"] => {
            out(http("POST", "/system/install/restart", Some("{}".into())))
        }
        ["system", "install", id] => system_install(id),
        ["system", "update"] | ["system", "update", "status"] => system_update_status(),
        ["system", "update", "check", rest @ ..] => {
            system_update_check(rest.contains(&"--allow-downgrade"), false)
        }
        ["system", "update", "apply", rest @ ..] => {
            system_update_check(rest.contains(&"--allow-downgrade"), true)
        }
        ["system", "update", "try"] => out(http("POST", "/system/update/try", Some("{}".into()))),
        ["note", n, rest @ ..] => {
            let note: u8 = n.parse().unwrap_or(69).min(127);
            let vel: u8 = rest
                .first()
                .and_then(|v| v.parse().ok())
                .unwrap_or(90)
                .clamp(1, 127);
            let secs: f32 = rest
                .get(1)
                .and_then(|v| v.parse().ok())
                .unwrap_or(1.0f32)
                .clamp(0.05, 30.0);
            out(http(
                "POST",
                "/midi",
                Some(format!("{{\"bytes\":[144,{note},{vel}]}}")),
            ));
            std::thread::sleep(Duration::from_secs_f32(secs));
            out(http(
                "POST",
                "/midi",
                Some(format!("{{\"bytes\":[128,{note},0]}}")),
            ));
        }
        ["gain", db] => out(http(
            "POST",
            "/master",
            Some(format!("{{\"db\":{}}}", db.parse::<f32>().unwrap_or(-18.0))),
        )),
        ["run", v] => out(http(
            "POST",
            "/engine",
            Some(format!("{{\"run\":{}}}", *v == "on")),
        )),
        ["panic"] => out(http("POST", "/panic", Some("{}".into()))),
        ["scenes"] => out(http("GET", "/scenes", None)),
        ["load", name] => out(http(
            "POST",
            &format!("/scenes/{}/load", name.replace(' ', "%20")),
            Some("{}".into()),
        )),
        ["save", name] => out(http(
            "POST",
            &format!("/scenes/{}/save", name.replace(' ', "%20")),
            Some("{}".into()),
        )),
        ["record", "on", "--allow-missing"] => out(http(
            "POST",
            "/record",
            Some("{\"on\":true,\"allow_missing\":true}".into()),
        )),
        ["record", "ready"] => out(http("GET", "/record/ready", None)),
        ["audio", "restart-devices"] => {
            out(http("POST", "/audio/restart-devices", Some("{}".into())))
        }
        ["audio", "recovery"] => out(http("GET", "/audio/restart-devices", None)),
        ["record", v] => out(http(
            "POST",
            "/record",
            Some(format!("{{\"on\":{}}}", *v == "on")),
        )),
        ["devices"] => out(http("GET", "/devices", None)),
        ["devices", "show"] => devices_show(None),
        ["devices", "show", key] => devices_show(Some(key)),
        ["devices", "snapshot", key] => out(http(
            "POST",
            &format!("/devices/{}/snapshot", key.replace(' ', "%20")),
            Some("{}".into()),
        )),
        ["devices", "reapply", key] => out(http(
            "POST",
            &format!("/devices/{}/reapply", key.replace(' ', "%20")),
            Some("{\"confirm\":true}".into()),
        )),
        ["devices", "telemetry", key] => out(http(
            "GET",
            &format!(
                "/devices/{}/telemetry?hz=20&ms=1000",
                key.replace(' ', "%20")
            ),
            None,
        )),
        ["devices", "telemetry", key, hz] => out(http(
            "GET",
            &format!(
                "/devices/{}/telemetry?hz={}&ms=1000",
                key.replace(' ', "%20"),
                hz
            ),
            None,
        )),
        ["devices", "telemetry", key, hz, ms] => out(http(
            "GET",
            &format!(
                "/devices/{}/telemetry?hz={}&ms={}",
                key.replace(' ', "%20"),
                hz,
                ms
            ),
            None,
        )),
        ["devices", "mic", key, "on"] => out(http(
            "POST",
            &format!("/devices/{}/mic", key.replace(' ', "%20")),
            Some("{\"on\":true,\"confirm\":true}".into()),
        )),
        ["devices", "mic", key, "off"] => out(http(
            "POST",
            &format!("/devices/{}/mic", key.replace(' ', "%20")),
            Some("{\"on\":false}".into()),
        )),
        ["measure", "strike"] | ["measure", "strike", "--rehearse"] => {
            let rehearse = a.len() == 3;
            // Print the cue immediately; the HTTP call blocks for up to 60 s.
            let cue = if rehearse {
                "REHEARSAL — no strike needed: the Base injects one note on the Zero's input and times it to the synth.".to_string()
            } else {
                http("GET", "/measure/strike/cue", None)
                    .ok()
                    .and_then(|b| serde_json::from_str::<serde_json::Value>(&b).ok())
                    .and_then(|v| v["cue"].as_str().map(|s| s.to_string()))
                    .unwrap_or_else(|| {
                        "GO — strike the Trillium Zero once, then keep still.".into()
                    })
            };
            println!("{cue}");
            let _ = std::io::Write::flush(&mut std::io::stdout());
            out(http_timeout(
                "POST",
                "/measure/strike",
                Some(format!("{{\"timeout_s\":60,\"rehearse\":{rehearse}}}")),
                75,
            ))
        }
        ["apps", rest @ ..] => {
            if let Err(e) = apps_cli::run(rest) {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        ["zero", rest @ ..] => zero_cli(rest),
        ["firmware", rest @ ..] => firmware_cli(rest),
        ["midi", rest @ ..] => midi_cli(rest),
        ["engines", rest @ ..] => engines_cli(rest),
        ["music", rest @ ..] => music_cli::run(rest, &http),
        ["playback", rest @ ..] => playback_cli(rest),
        ["fabric", rest @ ..] => fabric_cli(rest),
        ["eq", rest @ ..] => eq_cli::run(rest, &|m, p, b| http_timeout(m, p, b, 40)),
        ["net"] | ["net", "status"] => out(http("GET", "/aoip", None)),
        ["net", "show"] => out(http("GET", "/aoip", None).map(|b| {
            serde_json::from_str::<serde_json::Value>(&b)
                .map(|v| serde_json::to_string_pretty(&v["config"]).unwrap_or_default())
                .unwrap_or(b)
        })),
        ["net", "ptp"] => out(http("GET", "/net/ptp", None)),
        ["net", "mode"] => out(http("GET", "/settings", None).map(|b| {
            let v: serde_json::Value = serde_json::from_str(&b).unwrap_or_default();
            let p = v["settings"]["system"]["profile"].as_str().unwrap_or("");
            format!("{p}\n")
        })),
        ["net", "mode", m] => {
            let mode = match tbase_core::settings::System::parse_profile(m) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            };
            if mode == "multi-device" {
                eprintln!("Note: multi-device starts PTP, stops AirPlay 2 receive, and switches Energy-Efficient Ethernet off on eth0 (the link may drop for a few seconds).");
            } else {
                eprintln!("Note: AirPlay mode stops PTP, starts AirPlay 2 receive, and turns Energy-Efficient Ethernet back on if this unit switched it off (that can also drop the link for a few seconds).");
            }
            out(http("GET", "/settings", None).and_then(|b| {
                let mut v: serde_json::Value =
                    serde_json::from_str(&b).map_err(|e| e.to_string())?;
                v["settings"]["system"]["profile"] = serde_json::Value::String(mode);
                http("PUT", "/settings", Some(v["settings"].to_string()))
            }))
        }
        ["net", "discover"] => out(http("POST", "/aoip/discover", Some("{}".into()))),
        ["net", "off"] => out(http("POST", "/aoip/off", Some("{}".into()))),
        ["net", "set", f] => {
            let body = if *f == "-" {
                let mut b = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut b)
                    .map(|_| b)
                    .map_err(|e| e.to_string())
            } else {
                std::fs::read_to_string(f).map_err(|e| e.to_string())
            };
            out(body.and_then(|b| http("PUT", "/aoip", Some(b))))
        }
        ["flash", rest @ ..] => std::process::exit(flash::cli(rest)),
        ["storage", rest @ ..] => std::process::exit(storage_cli::run(rest, http)),
        ["firstrun", rest @ ..] => std::process::exit(firstrun_cli::run(rest, http)),
        ["drivetest", rest @ ..] => std::process::exit(drivetest_cli::run(rest, http)),
        ["update", rest @ ..] => std::process::exit(update_cli::run(rest, &config_dir(), port())),
        ["inputs"] => out(http("GET", "/midi/inputs", None)),
        ["input"] => out(http("GET", "/input", None)),
        ["input", "source", glob] => out(http(
            "POST",
            "/input",
            Some(format!("{{\"source\":{}}}", json_str(glob))),
        )),
        ["input", "gain", db] => out(http(
            "POST",
            "/input",
            Some(format!(
                "{{\"gain_db\":{}}}",
                db.parse::<f32>().unwrap_or(0.0)
            )),
        )),
        ["input", "record", v] => out(http(
            "POST",
            "/input",
            Some(format!("{{\"record\":{}}}", *v == "on")),
        )),
        ["input", "monitor", "off"] => {
            out(http("POST", "/input", Some("{\"monitor\":false}".into())))
        }
        ["input", "sources"] => out(http("GET", "/input", None)),
        ["input", "source-set", id, "record", v] => out(http(
            "POST",
            &format!("/input/sources/{id}"),
            Some(format!("{{\"record\":{}}}", *v == "on")),
        )),
        ["input", "source-set", id, "enabled", v] => out(http(
            "POST",
            &format!("/input/sources/{id}"),
            Some(format!("{{\"enabled\":{}}}", *v == "on")),
        )),
        ["input", "source-set", id, "gain", db] => out(http(
            "POST",
            &format!("/input/sources/{id}"),
            Some(format!(
                "{{\"gain_db\":{}}}",
                db.parse::<f32>().unwrap_or(0.0)
            )),
        )),
        ["input", "source-set", id, "monitor", "off"] => out(http(
            "POST",
            &format!("/input/sources/{id}"),
            Some("{\"monitor\":false}".into()),
        )),
        ["input", "source-set", id, "monitor", "on"] => out(http(
            "POST",
            &format!("/input/sources/{id}"),
            Some("{\"monitor\":true,\"confirm\":true}".into()),
        )),

        _ => {
            eprintln!("usage: {} pair [--rotate|--qr] | status | system | system drives [--json] | system install DRIVE_ID|--status|--cancel|--restart | system update [status|check|apply|try] | note N [VEL] [SECS] | gain DB | run on|off | panic | scenes | load NAME | save NAME | record on|off | record on --allow-missing | record ready | audio restart-devices|recovery | devices [snapshot KEY | reapply KEY | telemetry KEY [HZ [MS]] | mic KEY on|off | show [KEY]] | measure strike [--rehearse] | apps [list | show ID | validate FILE | enable ID | disable ID] | zero [show|schema|presets|preset ID|set NAME=VALUE..|action A|export|import FILE|save-preset NAME|auto on|off] | firmware [list|images|backups|fetch|inspect FILE|flash [IMAGE] --dry-run|--yes|restore [BACKUP] --dry-run|--yes|job] | midi [routes | route add FROM TO [--ch 1,2] [--to-ch N] [--keys LO-HI] [--types note,cc] [--transpose N] [--name TEXT] | route rm|on|off ID | profile set MATCH key=value.. | profile rm MATCH | monitor [--follow|--csv|--clear] | reset] | engines [list | start ID | stop ID | sound ID FILE | program ID CH PROG | scene ID] | inputs | input [source GLOB | gain DB | record on|off | monitor off | sources | source-set ID record|enabled|gain|monitor ...] | {} | {} | {} | {} | {} | {} | {}", prog(), flash::USAGE, music_cli::USAGE, eq_cli::USAGE, update_cli::USAGE, storage_cli::USAGE, firstrun_cli::USAGE, drivetest_cli::USAGE);
            std::process::exit(2);
        }
    }
}

/// Human-readable Trillium Zero summary: sensors, which sensor path makes notes, key settings.
fn devices_show(only: Option<&str>) {
    let body = match http("GET", "/devices", None) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
    let zeros = v["zeros"].as_array().cloned().unwrap_or_default();
    let mut shown = 0;
    for z in zeros.iter().filter(|z| only.is_none_or(|k| z["key"] == k)) {
        shown += 1;
        let up = if z["found"].is_null() {
            "disconnected"
        } else {
            "connected"
        };
        println!(
            "Trillium Zero {}  ({up}, firmware {}, profile {})",
            z["key"].as_str().unwrap_or("?"),
            z["hello"]["firmware"].as_str().unwrap_or("?"),
            z["profile_state"].as_str().unwrap_or("?")
        );
        println!("Sensors:");
        for s in z["sensors"].as_array().cloned().unwrap_or_default() {
            println!(
                "  {:<20} {:<12} {}",
                s["label"].as_str().unwrap_or(""),
                s["state"].as_str().unwrap_or("").replace('_', " "),
                s["detail"].as_str().unwrap_or("")
            );
        }
        let np = &z["note_path"];
        println!(
            "Notes: {}{}",
            np["summary"].as_str().unwrap_or("?"),
            if np["strike_ready"] == true {
                "  [strike ready]"
            } else {
                ""
            }
        );
        if let Some(h) = np["hint"].as_str().filter(|h| !h.is_empty()) {
            println!("  {h}");
        }
        let get = |id: u64| {
            z["params"]
                .as_array()
                .and_then(|a| a.iter().find(|p| p["id"] == id))
                .map(|p| p["value"].to_string())
                .unwrap_or_else(|| "?".into())
        };
        println!("Settings: mode {} · tap percussion {} (ch {} note {}) · strike directions {} · tap threshold {} centi-g · mic {}", get(14), get(11), get(12), get(13), get(31), get(25), if z["mic"] == true { "on" } else { "off" });
    }
    if shown == 0 {
        println!("No Trillium Zero found.");
    }
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// Name this binary was run as (`tbasectl` or the `trillium-base` alias).
fn prog() -> String {
    std::env::args()
        .next()
        .and_then(|a| {
            std::path::Path::new(&a)
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
        })
        .unwrap_or_else(|| "tbasectl".into())
}

fn die(e: impl std::fmt::Display) -> ! {
    eprintln!("{e}");
    std::process::exit(1)
}

fn get_json(path: &str) -> serde_json::Value {
    serde_json::from_str(&http("GET", path, None).unwrap_or_else(|e| die(e))).unwrap_or_default()
}

/// Splits `--key KEY` out of the arguments; without it, the first connected Zero.
fn zero_key(args: &[&str]) -> (String, Vec<String>) {
    let mut key = None;
    let mut rest = vec![];
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if *a == "--key" {
            key = it.next().map(|k| k.to_string());
        } else {
            rest.push(a.to_string());
        }
    }
    let key = key.unwrap_or_else(|| {
        let v = get_json("/devices");
        v["zeros"]
            .as_array()
            .and_then(|z| {
                z.iter()
                    .find(|z| !z["found"].is_null())
                    .and_then(|z| z["key"].as_str().map(str::to_string))
            })
            .unwrap_or_else(|| die("no Trillium Zero connected (or pass --key KEY)"))
    });
    (key, rest)
}

fn enc(k: &str) -> String {
    k.replace(' ', "%20")
}

fn zero_cli(args: &[&str]) {
    use tbase_core::zero_map::{self, Kind};
    let show_val = |s: &zero_map::Spec, v: u64| -> String {
        let v16 = v as u16;
        match s.kind {
            Kind::Channel => format!("ch {}", v + 1),
            Kind::Note => {
                let d = zero_map::gm_drum(v16);
                if s.group == "strikes" && !d.is_empty() {
                    format!("{v} {} ({d})", zero_map::note_name(v16))
                } else {
                    format!("{v} {}", zero_map::note_name(v16))
                }
            }
            Kind::Bool => (if v == 1 { "on" } else { "off" }).into(),
            Kind::Choice => s
                .choices
                .iter()
                .find(|c| c.0 as u64 == v)
                .map(|c| c.1.to_string())
                .unwrap_or_else(|| v.to_string()),
            _ => format!(
                "{v}{}",
                if s.unit.is_empty() {
                    String::new()
                } else {
                    format!(" {}", s.unit)
                }
            ),
        }
    };
    match args.first().copied().unwrap_or("show") {
        "schema" => {
            for (g, label, _) in zero_map::GROUPS {
                println!("{label}");
                for s in zero_map::SPECS.iter().filter(|s| s.group == *g) {
                    let range = if s.choices.is_empty() {
                        format!("{}..{}", s.min, s.max)
                    } else {
                        s.choices
                            .iter()
                            .map(|c| format!("{}={}", c.0, c.1))
                            .collect::<Vec<_>>()
                            .join(", ")
                    };
                    println!(
                        "  {:>2} {:<24} {:<34} default {:<6} {range}",
                        s.id, s.key, s.name, s.default
                    );
                }
            }
        }
        "presets" => {
            for p in get_json("/zero/presets")["presets"]
                .as_array()
                .cloned()
                .unwrap_or_default()
            {
                println!(
                    "{:<16} {:<22} {}{}",
                    p["id"].as_str().unwrap_or(""),
                    p["name"].as_str().unwrap_or(""),
                    p["summary"].as_str().unwrap_or(""),
                    if p["builtin"] == false {
                        "  (saved)"
                    } else {
                        ""
                    }
                );
            }
        }
        "show" => {
            let (key, _) = zero_key(&args[args.len().min(1)..]);
            let v = get_json("/devices");
            let Some(z) = v["zeros"]
                .as_array()
                .and_then(|a| a.iter().find(|z| z["key"] == key.as_str()).cloned())
            else {
                die("not found")
            };
            println!(
                "Trillium Zero {key} · firmware {} · {}{}",
                z["hello"]["firmware"].as_str().unwrap_or("?"),
                z["summary"].as_str().unwrap_or(""),
                z["preset"]
                    .as_str()
                    .filter(|p| !p.is_empty())
                    .map(|p| format!(" · mapping \"{p}\""))
                    .unwrap_or_default()
            );
            println!(
                "Profile: {}, {}",
                z["profile_state"].as_str().unwrap_or("?"),
                if z["manual"] == true {
                    "re-applied by hand"
                } else {
                    "re-applied automatically on connect"
                }
            );
            let params = z["params"].as_array().cloned().unwrap_or_default();
            for (g, label, _) in zero_map::GROUPS {
                println!("{label}");
                for s in zero_map::SPECS.iter().filter(|s| s.group == *g) {
                    let Some(p) = params.iter().find(|p| p["id"] == s.id as u64) else {
                        continue;
                    };
                    let val = p["value"].as_u64().unwrap_or(0);
                    let stored = p["stored"].as_u64();
                    let mark = match stored {
                        Some(x) if x != val => format!("   (stored: {})", show_val(s, x)),
                        _ => String::new(),
                    };
                    println!("  {:>2} {:<34} {}{mark}", s.id, s.name, show_val(s, val));
                }
            }
        }
        "set" => {
            let (key, rest) = zero_key(&args[1..]);
            let mut vals = serde_json::Map::new();
            let mut save = true;
            for a in &rest {
                if a == "--no-save" {
                    save = false;
                    continue;
                }
                let (k, v) = a
                    .split_once('=')
                    .unwrap_or_else(|| die(format!("expected NAME=VALUE, got {a}")));
                let spec = zero_map::lookup(k)
                    .unwrap_or_else(|| die(format!("unknown setting {k} (see: zero schema)")));
                let n = zero_map::parse_value(spec, v).unwrap_or_else(|e| die(e));
                vals.insert(spec.id.to_string(), serde_json::json!(n));
            }
            if vals.is_empty() {
                die("usage: zero set NAME=VALUE ... (names: zero schema; notes as C2 or 36; channels 1-16)");
            }
            out(http(
                "POST",
                &format!("/devices/{}/settings", enc(&key)),
                Some(serde_json::json!({ "values": vals, "save": save }).to_string()),
            ));
        }
        "preset" => {
            let (key, rest) = zero_key(&args[1..]);
            let id = rest
                .iter()
                .find(|a| !a.starts_with("--"))
                .cloned()
                .unwrap_or_else(|| die("usage: zero preset ID (see: zero presets)"));
            let scene = !rest.iter().any(|a| a == "--no-scene");
            out(http(
                "POST",
                &format!("/devices/{}/preset", enc(&key)),
                Some(serde_json::json!({ "id": id, "scene": scene }).to_string()),
            ));
        }
        "action" => {
            let (key, rest) = zero_key(&args[1..]);
            let a = rest.first().cloned().unwrap_or_else(|| die("usage: zero action panic|recalibrate|led-test|restore-defaults|zero-orientation"));
            out(http(
                "POST",
                &format!("/devices/{}/action", enc(&key)),
                Some(serde_json::json!({ "action": a }).to_string()),
            ));
        }
        "export" => {
            let (key, _) = zero_key(&args[1..]);
            out(http("GET", &format!("/devices/{}/export", enc(&key)), None));
        }
        "import" => {
            let (key, rest) = zero_key(&args[1..]);
            let f = rest
                .first()
                .cloned()
                .unwrap_or_else(|| die("usage: zero import FILE.json"));
            let j: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&f).unwrap_or_else(|e| die(e)))
                    .unwrap_or_else(|e| die(e));
            out(http(
                "POST",
                &format!("/devices/{}/import", enc(&key)),
                Some(serde_json::json!({ "preset": j }).to_string()),
            ));
        }
        "save-preset" => {
            let (key, rest) = zero_key(&args[1..]);
            let name = rest.join(" ");
            if name.is_empty() {
                die("usage: zero save-preset NAME");
            }
            out(http(
                "POST",
                "/zero/presets",
                Some(serde_json::json!({ "name": name, "key": key }).to_string()),
            ));
        }
        "auto" => {
            let (key, rest) = zero_key(&args[1..]);
            let manual = match rest.first().map(String::as_str) {
                Some("on") => false,
                Some("off") => true,
                _ => die("usage: zero auto on|off"),
            };
            out(http(
                "POST",
                &format!("/devices/{}/auto", enc(&key)),
                Some(serde_json::json!({ "manual": manual }).to_string()),
            ));
        }
        other => die(format!("unknown: zero {other}")),
    }
}

fn fw_data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/share")
        })
        .join(tbase_core::legacy::DIR)
}

/// Same allow-list and image directory as the service (see tbased's firmware module).
fn fw_local() -> (tbase_firmware::Config, tbase_firmware::Paths) {
    let data = fw_data_dir();
    let cfg = tbase_firmware::Config::load(Some(&config_dir().join("firmware-boards.toml")))
        .unwrap_or_else(|e| die(e));
    (cfg, tbase_firmware::Paths::under(&data.join("firmware")))
}

fn fw_json(r: Result<String, String>) -> serde_json::Value {
    match r {
        Ok(b) => serde_json::from_str(&b).unwrap_or(serde_json::Value::Null),
        Err(e) => die(e),
    }
}

fn fw_opt<'a>(args: &'a [&'a str], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| *a == name)
        .and_then(|i| args.get(i + 1).copied())
}

fn fw_positional<'a>(args: &'a [&'a str]) -> Option<&'a str> {
    let takes = ["--port", "--file", "--version", "--commit", "--board"];
    let mut skip = false;
    for a in args {
        if skip {
            skip = false;
            continue;
        }
        if takes.contains(a) {
            skip = true;
        } else if !a.starts_with("--") {
            return Some(a);
        }
    }
    None
}

fn fw_status_text(st: &serde_json::Value) -> String {
    let s = |k: &str| st[k].as_str().unwrap_or("?").to_string();
    match st["state"].as_str().unwrap_or("") {
        "current" => format!("up to date ({})", s("installed")),
        "update_available" => format!("update available: {} → {}", s("installed"), s("available")),
        "newer_than_available" => format!(
            "running {}, newer than the newest image here ({})",
            s("installed"),
            s("available")
        ),
        "no_image" => format!(
            "running {}; no image fetched yet (firmware fetch)",
            s("installed")
        ),
        _ => "version unknown".into(),
    }
}

fn fw_print_boards(v: &serde_json::Value) {
    let boards = v["boards"].as_array().cloned().unwrap_or_default();
    if boards.is_empty() {
        println!("No allow-listed board on USB.");
    }
    for f in &boards {
        let g = |k: &str| f[k].as_str().unwrap_or("").to_string();
        println!(
            "{}  USB {} · {} \"{}\" ({}) {}",
            g("label"),
            g("port"),
            g("usb_id"),
            g("product"),
            g("manufacturer"),
            g("serial")
        );
        println!(
            "  installed {} · latest {} · {}",
            f["installed"].as_str().unwrap_or("?"),
            f["latest"].as_str().unwrap_or("none fetched"),
            fw_status_text(&f["status"])
        );
        if f["flashable"].as_bool() == Some(true) {
            println!(
                "  flashable{}",
                if f["mode"] == "bootloader" {
                    " · in its UF2 bootloader now"
                } else if f["can_enter_bootloader"].as_bool() == Some(true) {
                    " · restarts into its bootloader on request"
                } else {
                    ""
                }
            );
            if f["mode"] == "running" && f["can_enter_bootloader"].as_bool() != Some(true) {
                println!("  {}", g("manual_bootloader"));
            }
        } else {
            println!("  read-only: {}", g("reason"));
        }
    }
    let imgs = v["images"].as_array().map(|a| a.len()).unwrap_or(0);
    let bks = v["backups"].as_array().map(|a| a.len()).unwrap_or(0);
    println!(
        "{imgs} image(s), {bks} backup(s) on the Base.{}",
        if v["job"]["running"].as_bool() == Some(true) {
            " A firmware job is running (firmware job)."
        } else {
            ""
        }
    );
}

fn fw_print_plan(p: &serde_json::Value) {
    println!(
        "{} on USB {} ({}): {} → {}  [{}]",
        p["label"].as_str().unwrap_or("?"),
        p["port"].as_str().unwrap_or("?"),
        p["mode"].as_str().unwrap_or("?"),
        p["installed"].as_str().unwrap_or("?"),
        p["image_version"].as_str().unwrap_or("?"),
        fw_status_text(&p["status"])
    );
    println!(
        "image {}  sha256 {}",
        p["image"].as_str().unwrap_or("?"),
        p["sha256"].as_str().unwrap_or("?")
    );
    for (i, st) in p["steps"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        println!("  {}. {}", i + 1, st.as_str().unwrap_or(""));
    }
    for w in p["warnings"].as_array().cloned().unwrap_or_default() {
        println!("  note: {}", w.as_str().unwrap_or(""));
    }
}

fn firmware_cli(args: &[&str]) {
    let json = args.contains(&"--json");
    let show = |v: &serde_json::Value| println!("{}", serde_json::to_string_pretty(v).unwrap());
    match args.first().copied().unwrap_or("list") {
        "list" | "boards" => {
            let v = fw_json(http_timeout("GET", "/firmware/boards", None, 20));
            if json {
                show(&v)
            } else {
                fw_print_boards(&v)
            }
        }
        "images" | "backups" => {
            let v = fw_json(http_timeout("GET", "/firmware/boards", None, 20));
            let list = &v[args[0]];
            if json {
                show(list);
            } else if args[0] == "images" {
                for i in list.as_array().cloned().unwrap_or_default() {
                    println!(
                        "{}  {}  {}  {}",
                        i["name"].as_str().unwrap_or(""),
                        i["version"].as_str().unwrap_or("?"),
                        if i["report"]["ok"].as_bool() == Some(true) {
                            "valid".to_string()
                        } else {
                            format!("refused: {}", i["report"]["problem"].as_str().unwrap_or(""))
                        },
                        i["manifest"]["source"].as_str().unwrap_or("")
                    );
                }
            } else {
                for b in list.as_array().cloned().unwrap_or_default() {
                    println!(
                        "{}  was {}  {}{}",
                        b["id"].as_str().unwrap_or(""),
                        b["meta"]["version"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .unwrap_or("?"),
                        if b["restorable"].as_bool() == Some(true) {
                            "restorable"
                        } else {
                            "not restorable"
                        },
                        b["meta"]["note"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(|n| format!("  ({n})"))
                            .unwrap_or_default()
                    );
                }
            }
        }
        "fetch" => {
            let rest = &args[1..];
            let v = if let Some(f) = fw_opt(rest, "--file") {
                let (cfg, p) = fw_local();
                let b = cfg
                    .boards
                    .iter()
                    .find(|b| b.not_flashable().is_none())
                    .unwrap_or_else(|| die("no flashable board in the allow-list"));
                serde_json::json!(tbase_firmware::fetch::import_file(
                    &cfg,
                    &p.images,
                    b,
                    std::path::Path::new(f),
                    fw_opt(rest, "--version"),
                    fw_opt(rest, "--commit")
                )
                .unwrap_or_else(|e| die(e)))
            } else if rest.contains(&"--release") {
                fw_json(http_timeout(
                    "POST",
                    "/firmware/fetch",
                    Some(r#"{"source":"release"}"#.into()),
                    90,
                ))
            } else {
                let (cfg, p) = fw_local();
                let b = cfg
                    .boards
                    .iter()
                    .find(|b| b.not_flashable().is_none())
                    .unwrap_or_else(|| die("no flashable board in the allow-list"));
                serde_json::json!(tbase_firmware::fetch::fetch_ci(&cfg, &p.images, b).unwrap_or_else(|e| die(format!("{e}\nOn a machine with gh: scripts/fetch-firmware.sh (copies the build here), or: firmware fetch --release | --file F.uf2 --version X.Y.Z"))))
            };
            if json {
                show(&v)
            } else {
                println!(
                    "stored {} (version {}, sha256 {})",
                    v["name"].as_str().unwrap_or("?"),
                    v["version"].as_str().unwrap_or("?"),
                    v["report"]["sha256"].as_str().unwrap_or("?")
                )
            }
        }
        "inspect" | "check" => {
            let sel = fw_positional(&args[1..])
                .unwrap_or_else(|| die("usage: firmware inspect FILE.uf2|IMAGE|latest"));
            let (cfg, p) = fw_local();
            let b = cfg
                .boards
                .iter()
                .find(|b| b.not_flashable().is_none())
                .unwrap_or_else(|| die("no flashable board in the allow-list"));
            let path = tbase_firmware::cli::resolve_image(&cfg, &p, sel).unwrap_or_else(|e| die(e));
            let f = path.to_str().unwrap_or(sel);
            let bytes = std::fs::read(&path).unwrap_or_else(|e| die(format!("{f}: {e}")));
            let r = tbase_firmware::uf2::check(b.uf2.as_ref().unwrap(), &bytes);
            if json {
                show(&serde_json::json!(r));
            } else if r.ok {
                println!("OK application-only for {}: 0x{:08X}..0x{:08X} ({} blocks, {} bytes), version {}, sha256 {}", b.label, r.start, r.end, r.blocks, r.payload, tbase_firmware::store::version_from_name(f).unwrap_or_else(|| "unknown".into()), r.sha256);
            } else {
                println!("refused: {}", r.problem.unwrap_or_default());
            }
            if !r.ok {
                std::process::exit(1);
            }
        }
        "flash" | "restore" => {
            let rest = &args[1..];
            let restore = args[0] == "restore";
            let sel = fw_positional(rest).unwrap_or("");
            let mut req = serde_json::json!({ "port": fw_opt(rest, "--port").unwrap_or(""), "restore": restore, "allow_downgrade": rest.contains(&"--allow-downgrade") });
            req[if restore { "backup" } else { "image" }] = serde_json::json!(if restore {
                sel
            } else if sel.is_empty() {
                "latest"
            } else {
                sel
            });
            let plan = fw_json(http_timeout(
                "POST",
                "/firmware/plan",
                Some(req.to_string()),
                20,
            ));
            let yes = rest.contains(&"--yes");
            if rest.contains(&"--dry-run") || !yes {
                if json {
                    show(&serde_json::json!({ "plan": plan, "written": false }))
                } else {
                    fw_print_plan(&plan);
                    println!(
                        "Dry run: nothing written.{}",
                        if yes {
                            ""
                        } else {
                            " Add --yes to write the board's flash."
                        }
                    );
                }
                return;
            }
            req["confirm"] = plan["confirm_code"].clone();
            if !json {
                fw_print_plan(&plan);
            }
            let started = fw_json(http_timeout(
                "POST",
                "/firmware/flash",
                Some(req.to_string()),
                20,
            ));
            let id = started["id"].clone();
            let mut seen = 0;
            loop {
                std::thread::sleep(Duration::from_millis(700));
                let j = fw_json(http_timeout("GET", "/firmware/job", None, 10));
                if j["id"] != id {
                    die("the firmware job was replaced");
                }
                let log = j["log"].as_array().cloned().unwrap_or_default();
                if !json {
                    for l in log.iter().skip(seen) {
                        println!(
                            "[{}] {}",
                            l[1].as_str().unwrap_or(""),
                            l[2].as_str().unwrap_or("")
                        );
                    }
                }
                seen = log.len();
                if j["running"].as_bool() != Some(true) {
                    if json {
                        show(&j);
                    }
                    if let Some(e) = j["error"].as_str() {
                        die(format!("stopped: {e}"));
                    }
                    let ok = j["outcome"]["ok"].as_bool() == Some(true);
                    if !json {
                        println!(
                            "{}: {} → {} (backup {})",
                            if ok { "Done" } else { "Finished with problems" },
                            j["outcome"]["before"].as_str().unwrap_or("?"),
                            j["outcome"]["after"].as_str().unwrap_or("?"),
                            j["outcome"]["backup"].as_str().unwrap_or("?")
                        );
                    }
                    std::process::exit(if ok { 0 } else { 2 });
                }
            }
        }
        "job" => {
            let v = fw_json(http_timeout("GET", "/firmware/job", None, 10));
            if v.is_null() && !json {
                println!("No firmware job since tbased started.")
            } else {
                show(&v)
            }
        }
        // Older Devices-card commands.
        "status" => out(http_timeout("GET", "/firmware", None, 20)),
        "latest" => out(http_timeout("GET", "/firmware?refresh=1", None, 20)),
        "update" => {
            let (key, rest) = zero_key(&args[1..]);
            let f = rest
                .iter()
                .find(|a| !a.starts_with("--"))
                .cloned()
                .unwrap_or_else(|| die("usage: firmware update FILE.uf2 --confirm"));
            let name = std::path::Path::new(&f)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            if !rest.iter().any(|a| a == "--confirm") {
                die("This writes the board's flash. Check the image first (firmware inspect FILE), then add --confirm.");
            }
            let down = rest.iter().any(|a| a == "--allow-downgrade");
            out(http_timeout("POST", "/firmware/update", Some(serde_json::json!({ "key": key, "name": name, "confirm": true, "allow_downgrade": down }).to_string()), 150));
        }
        other => die(format!("unknown: firmware {other}\n{FW_USAGE}")),
    }
}

const FW_USAGE: &str = "firmware [list | images | backups | fetch [--release | --file F.uf2 [--version X.Y.Z] [--commit SHA]] | inspect FILE.uf2 | flash [IMAGE|latest] [--port P] [--allow-downgrade] [--dry-run|--yes] | restore [BACKUP] [--port P] [--dry-run|--yes] | job] [--json]";

fn qenc(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~*".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn note_arg(s: &str) -> u8 {
    s.parse::<u8>()
        .ok()
        .or_else(|| tbase_core::zero_map::note_number(s))
        .filter(|n| *n <= 127)
        .unwrap_or_else(|| die(format!("not a note: {s} (0-127 or a name like C4)")))
}

fn print_router(v: &serde_json::Value) {
    let st = v["status"].as_array().cloned().unwrap_or_default();
    println!(
        "MIDI routes (scene plays on: {})",
        v["scene_engine"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("built-in synth")
    );
    for r in v["config"]["routes"]
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        let id = r["id"].as_str().unwrap_or("");
        let s = st
            .iter()
            .find(|x| x["id"] == id)
            .cloned()
            .unwrap_or_default();
        let mut opts = vec![];
        if let Some(c) = r["channels"].as_array().filter(|c| !c.is_empty()) {
            opts.push(format!(
                "ch {}",
                c.iter()
                    .map(|x| x.to_string())
                    .collect::<Vec<_>>()
                    .join(",")
            ));
        }
        if r["to_channel"].as_u64().unwrap_or(0) > 0 {
            opts.push(format!("-> ch {}", r["to_channel"]));
        }
        if r["note_lo"].as_u64() != Some(0) || r["note_hi"].as_u64() != Some(127) {
            opts.push(format!("keys {}-{}", r["note_lo"], r["note_hi"]));
        }
        if let Some(t) = r["types"].as_array().filter(|c| !c.is_empty()) {
            opts.push(
                t.iter()
                    .filter_map(|x| x.as_str())
                    .collect::<Vec<_>>()
                    .join("+"),
            );
        }
        if r["transpose"].as_i64().unwrap_or(0) != 0 {
            opts.push(format!(
                "transpose {:+}",
                r["transpose"].as_i64().unwrap_or(0)
            ));
        }
        let state = if s["active"].as_bool() == Some(true) {
            "live".to_string()
        } else {
            s["note"].as_str().unwrap_or("idle").to_string()
        };
        println!(
            "  {id:<20} {} -> {}  {}  [{state}]",
            r["from"].as_str().unwrap_or(""),
            r["to"].as_str().unwrap_or(""),
            opts.join(", ")
        );
    }
    let prof = v["config"]["profiles"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if !prof.is_empty() {
        println!("Device profiles");
        for p in prof {
            println!(
                "  {}  {}",
                p["matches"].as_str().unwrap_or(""),
                serde_json::to_string(&p).unwrap_or_default()
            );
        }
    }
    println!(
        "Sources: {}",
        v["sources"]
            .as_array()
            .map(|a| a
                .iter()
                .filter_map(|s| s["label"].as_str())
                .collect::<Vec<_>>()
                .join(", "))
            .unwrap_or_default()
    );
    println!(
        "Destinations: synth, scene, fluidsynth, zynaddsubfx{}",
        v["destinations"]
            .as_array()
            .map(|a| a
                .iter()
                .filter_map(|s| s["label"].as_str())
                .map(|l| format!(", \"*{l}*\""))
                .collect::<String>())
            .unwrap_or_default()
    );
}

fn midi_cli(args: &[&str]) {
    match args {
        [] | ["routes"] => print_router(&get_json("/midi/router")),
        ["reset"] => out(http("POST", "/midi/router/reset", Some("{}".into())).map(|_| "router reset: every input to the scene".into())),
        ["route", "add", from, to, rest @ ..] => {
            let mut b = serde_json::json!({ "from": from, "to": to });
            let mut it = rest.iter();
            while let Some(a) = it.next() {
                let v = it.next().unwrap_or_else(|| die(format!("{a} needs a value")));
                match *a {
                    "--ch" => b["channels"] = serde_json::json!(v.split(',').map(|c| c.trim().parse::<u8>().unwrap_or_else(|_| die("channels are 1-16"))).collect::<Vec<_>>()),
                    "--to-ch" => b["to_channel"] = serde_json::json!(v.parse::<u8>().unwrap_or_else(|_| die("--to-ch 1-16"))),
                    "--keys" => {
                        let (lo, hi) = v.split_once('-').unwrap_or_else(|| die("--keys LO-HI, e.g. C2-B3 or 36-59"));
                        b["note_lo"] = serde_json::json!(note_arg(lo));
                        b["note_hi"] = serde_json::json!(note_arg(hi));
                    }
                    "--types" => b["types"] = serde_json::json!(v.split(',').collect::<Vec<_>>()),
                    "--transpose" => b["transpose"] = serde_json::json!(v.parse::<i8>().unwrap_or_else(|_| die("--transpose -48..48"))),
                    "--name" => b["name"] = serde_json::json!(v),
                    _ => die(format!("unknown option {a}")),
                }
            }
            match http("POST", "/midi/router/routes", Some(b.to_string())) {
                Ok(t) => print_router(&serde_json::from_str(&t).unwrap_or_default()),
                Err(e) => die(e),
            }
        }
        ["route", "rm", id] => match http("DELETE", &format!("/midi/router/routes/{}", qenc(id)), None) {
            Ok(t) => print_router(&serde_json::from_str(&t).unwrap_or_default()),
            Err(e) => die(e),
        },
        ["route", on @ ("on" | "off"), id] => {
            let v = get_json("/midi/router");
            let mut r = v["config"]["routes"].as_array().and_then(|a| a.iter().find(|r| r["id"] == *id).cloned()).unwrap_or_else(|| die("no such route"));
            r["enabled"] = serde_json::json!(*on == "on");
            match http("PUT", &format!("/midi/router/routes/{}", qenc(id)), Some(r.to_string())) {
                Ok(t) => print_router(&serde_json::from_str(&t).unwrap_or_default()),
                Err(e) => die(e),
            }
        }
        ["profile", "set", m, kv @ ..] => {
            let v = get_json("/midi/router");
            let mut p = v["config"]["profiles"].as_array().and_then(|a| a.iter().find(|p| p["matches"] == *m).cloned()).unwrap_or_else(|| serde_json::json!({ "matches": m }));
            for a in kv {
                let (k, val) = a.split_once('=').unwrap_or_else(|| die("profile settings are key=value: enabled, channel, transpose, velocity_scale, velocity_fixed, block, name"));
                p[k] = match k {
                    "enabled" => serde_json::json!(matches!(val, "on" | "true" | "yes" | "1")),
                    "block" => serde_json::json!(val.split(',').filter(|x| !x.is_empty()).collect::<Vec<_>>()),
                    "name" => serde_json::json!(val),
                    "velocity_scale" => serde_json::json!(val.parse::<f32>().unwrap_or_else(|_| die("velocity_scale is a number"))),
                    "channel" | "velocity_fixed" => serde_json::json!(val.parse::<u8>().unwrap_or_else(|_| die(format!("{k} is a number")))),
                    "transpose" => serde_json::json!(val.parse::<i8>().unwrap_or_else(|_| die("transpose is a number"))),
                    _ => die(format!("unknown profile setting {k}")),
                };
            }
            match http("PUT", "/midi/router/profiles", Some(p.to_string())) {
                Ok(t) => print_router(&serde_json::from_str(&t).unwrap_or_default()),
                Err(e) => die(e),
            }
        }
        ["profile", "rm", m] => match http("DELETE", &format!("/midi/router/profiles?matches={}", qenc(m)), None) {
            Ok(t) => print_router(&serde_json::from_str(&t).unwrap_or_default()),
            Err(e) => die(e),
        },
        ["monitor", "--csv"] => out(http("GET", "/midi/monitor.csv", None)),
        ["monitor", "--clear"] => out(http("DELETE", "/midi/monitor", None).map(|_| "MIDI monitor cleared".into())),
        ["monitor", rest @ ..] => {
            let follow = rest.contains(&"--follow");
            let mut since = 0u64;
            let first = get_json("/midi/monitor?limit=40");
            let mut batch = first;
            loop {
                for e in batch["events"].as_array().cloned().unwrap_or_default() {
                    let to = e["to"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
                    println!("{:>9.3}s  {:<28} ch{:<2} {:<10} {:<16} -> {}", e["t"].as_f64().unwrap_or(0.0), e["source"].as_str().unwrap_or(""), e["ch"], e["kind"].as_str().unwrap_or(""), e["text"].as_str().unwrap_or(""), if to.is_empty() { "(filtered)".into() } else { to });
                }
                since = batch["last"].as_u64().unwrap_or(since);
                if !follow {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(300));
                batch = get_json(&format!("/midi/monitor?since={since}"));
            }
        }
        _ => die(format!("usage: {} midi [routes | route add FROM TO [opts] | route rm|on|off ID | profile set MATCH k=v.. | profile rm MATCH | monitor [--follow|--csv|--clear] | reset]", prog())),
    }
}

fn engines_cli(args: &[&str]) {
    match args {
        [] | ["list"] => {
            let v = get_json("/engines");
            for e in v["engines"].as_array().cloned().unwrap_or_default() {
                let state = if e["running"].as_bool() == Some(true) { "running" } else if e["installed"].as_bool() == Some(true) { "stopped" } else { "not installed" };
                println!("{:<12} {:<26} {:<8} {}  sound: {}", e["id"].as_str().unwrap_or(""), e["name"].as_str().unwrap_or(""), state, e["license"].as_str().unwrap_or(""), e["sound"].as_str().unwrap_or("-"));
            }
            println!("{} SoundFonts, {} ZynAddSubFX instruments", v["soundfonts"].as_array().map(|a| a.len()).unwrap_or(0), v["zyn_instruments"].as_array().map(|a| a.len()).unwrap_or(0));
        }
        ["start", id] => out(http("POST", &format!("/engines/{id}/start"), Some("{}".into()))),
        ["stop", id] => out(http("POST", &format!("/engines/{id}/stop"), Some("{}".into()))),
        ["sound", id, file] => out(http("POST", &format!("/engines/{id}/sound"), Some(serde_json::json!({ "file": file }).to_string()))),
        ["program", id, ch, p] => out(http("POST", &format!("/engines/{id}/program"), Some(serde_json::json!({ "channel": ch.parse::<u8>().unwrap_or(0), "program": p.parse::<u8>().unwrap_or(0) }).to_string()))),
        ["scene", id] => out(http("POST", &format!("/engines/{id}/scene"), Some("{}".into()))),
        _ => die(format!("usage: {} engines [list | start ID | stop ID | sound ID FILE | program ID CH PROG | scene ID]   (ID: fluidsynth, zynaddsubfx)", prog())),
    }
}

/// `playback`: who plays where (the playback arbiter); `playback stop [music|spoken]`.
fn playback_cli(args: &[&str]) {
    match args {
        [] | ["show"] => {
            let v = get_json("/playback");
            let zones = v["zones"].as_array().cloned().unwrap_or_default();
            if zones.is_empty() {
                println!("Nothing playing.");
                return;
            }
            for z in zones {
                let dest = z["dest_label"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or(z["dest"].as_str())
                    .unwrap_or("");
                match z["owner"].as_object() {
                    Some(o) => println!(
                        "{dest}: {} playing {}",
                        o.get("label").and_then(|x| x.as_str()).unwrap_or(""),
                        o.get("title")
                            .and_then(|x| x.as_str())
                            .filter(|t| !t.is_empty())
                            .map(|t| format!("\"{t}\""))
                            .unwrap_or_else(|| "(untitled)".into())
                    ),
                    None => println!("{dest}: quiet"),
                }
                if let Some(p) = z["parked"].as_object() {
                    println!(
                        "    last: {} ({})",
                        p.get("label").and_then(|x| x.as_str()).unwrap_or(""),
                        p.get("why").and_then(|x| x.as_str()).unwrap_or("")
                    );
                }
            }
        }
        ["json"] => out(http("GET", "/playback", None)),
        ["stop"] => out(http("POST", "/playback/stop", Some("{}".into()))),
        ["stop", k @ ("music" | "spoken")] => out(http(
            "POST",
            "/playback/stop",
            Some(format!("{{\"kind\":\"{k}\"}}")),
        )),
        _ => die(format!(
            "usage: {} playback [show | json | stop [music|spoken]]",
            prog()
        )),
    }
}

fn fabric_cli(args: &[&str]) {
    match args {
        [] | ["show"] => {
            let v = get_json("/fabric");
            let txt = |x: &serde_json::Value| x.as_str().unwrap_or("").to_string();
            println!("Origins:");
            for o in v["origins"].as_array().cloned().unwrap_or_default() {
                println!(
                    "  {:<11} {:<28} {:<8} -> {}",
                    txt(&o["kind"]),
                    txt(&o["label"]),
                    txt(&o["state"]),
                    o["targets"]
                        .as_array()
                        .map(|t| t.iter().map(txt).collect::<Vec<_>>().join(", "))
                        .unwrap_or_default()
                );
            }
            println!("Destinations:");
            for d in v["destinations"].as_array().cloned().unwrap_or_default() {
                println!(
                    "  {:<15} {:<28} {:<12} owner {}",
                    txt(&d["kind"]),
                    txt(&d["label"]),
                    txt(&d["health"]),
                    d["owner"].as_str().unwrap_or("-")
                );
            }
            println!("Links:");
            for l in v["links"].as_array().cloned().unwrap_or_default() {
                println!(
                    "  {} -> {}{}",
                    txt(&l["origin"]),
                    txt(&l["destination"]),
                    if l["tracked"].as_bool() == Some(true) {
                        ""
                    } else {
                        "  (untracked)"
                    }
                );
            }
            let orphans = v["orphans"].as_array().cloned().unwrap_or_default();
            if orphans.is_empty() {
                println!("No orphans.");
            } else {
                println!("Orphans (fix with: {} fabric reconcile):", prog());
                for o in orphans {
                    println!(
                        "  [{}] {}: {} {}",
                        txt(&o["action"]),
                        txt(&o["origin"]),
                        txt(&o["what"]),
                        txt(&o["detail"])
                    );
                }
            }
        }
        ["json"] => out(http("GET", "/fabric", None)),
        ["reconcile"] => out(http("POST", "/fabric/reconcile", Some("{}".into()))),
        _ => die(format!(
            "usage: {} fabric [show | json | reconcile]",
            prog()
        )),
    }
}

#[cfg(test)]
mod qr_tests {
    #[test]
    fn big_qr_only_when_it_fits_with_its_text() {
        // 1080p console (67 rows): a 41-line code fits; 720p (45 rows) does not.
        assert!(super::qr_fits(41, 67));
        assert!(!super::qr_fits(41, 45));
        // Not a terminal: no limit.
        assert!(super::qr_fits(41, 0));
    }
}
