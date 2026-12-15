// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! `trillium-base update [status | check | apply | rollback | auto]`: the on-device side
//! of signed application updates (logic in tbase_core::update, docs/updates.md).
//! Runs without tbased, so a rollback works when the console is down. The console's
//! Updates card starts apply and rollback in their own transient user unit
//! (`systemd-run --user`), so restarting tbased does not stop the updater.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tbase_core::settings::Settings;
use tbase_core::update::{self, Ctx, Host, Outcome};

pub const USAGE: &str =
    "update [status | check | apply | rollback | auto] [--source URL [--allow-http]] [--json]";

/// The version this build reports; `TBASE_VERSION` at build time overrides the crate
/// version (used for test releases).
pub const VERSION: &str = match option_env!("TBASE_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
}

pub fn state_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/share"))
        .join("trillium-base/updates")
}

/// Updates always install into ~/.local/bin (the image's unit prefers it over /usr/local/bin).
fn bin_dir() -> PathBuf {
    std::env::var_os("TBASE_BIN_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/bin"))
}

fn settings(config_dir: &std::path::Path) -> Settings {
    std::fs::read_to_string(config_dir.join("settings.toml"))
        .ok()
        .and_then(|s| Settings::from_toml(&s).ok())
        .unwrap_or_default()
}

pub fn image_version() -> Option<String> {
    let s = std::fs::read_to_string("/etc/trillium-release").ok()?;
    s.lines()
        .find_map(|l| l.strip_prefix("VERSION_ID="))
        .map(|v| v.trim().trim_matches('"').to_string())
        .filter(|v| !v.is_empty())
}

/// UTC, RFC 3339, from the system clock.
pub fn now_utc() -> String {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as i64;
    let (days, sod) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        sod / 3600,
        sod % 3600 / 60,
        sod % 60
    )
}

fn local_minute_of_day() -> u32 {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        (tm.tm_hour * 60 + tm.tm_min) as u32
    }
}

struct CurlHost {
    settings: Settings,
    allow_http: bool,
    port: u16,
    dir: PathBuf,
}

impl Host for CurlHost {
    fn fetch(&self, url: &str) -> Result<(Vec<u8>, String), String> {
        if !url.starts_with("https://") && !self.allow_http {
            return Err(format!("refusing a non-https URL: {url}"));
        }
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let tmp = self.dir.join(format!("download.{}", std::process::id()));
        let mut c = crate::net::curl(
            &self.settings,
            tbase_core::netpolicy::Feature::Updates,
            false,
        )?;
        c.args([
            "-fsSL",
            "--connect-timeout",
            "15",
            "--max-time",
            "600",
            "--retry",
            "2",
            "-A",
            &format!("trillium-base-updater/{VERSION}"),
        ]);
        if !self.allow_http {
            c.args(["--proto", "=https", "--proto-redir", "=https", "--tlsv1.2"]);
        }
        if url.starts_with("https://api.github.com/") {
            c.args(["-H", "Accept: application/vnd.github+json"]);
        }
        c.arg("-o").arg(&tmp).args(["-w", "%{url_effective}", url]);
        let o = c.output().map_err(|e| format!("curl: {e}"))?;
        if !o.status.success() {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!(
                "download failed ({}): {url}: {}",
                o.status,
                String::from_utf8_lossy(&o.stderr).trim()
            ));
        }
        let b = std::fs::read(&tmp).map_err(|e| e.to_string());
        let _ = std::fs::remove_file(&tmp);
        Ok((b?, String::from_utf8_lossy(&o.stdout).trim().to_string()))
    }
    fn restart(&self) -> Result<(), String> {
        // Only the console's own service; never tbase-mpd or anything else. As a hardened
        // system unit (privilege separation) the restart goes through tbase-privd.
        if std::path::Path::new("/etc/systemd/system/tbased.service").exists()
            && tbase_priv::client::available()
        {
            return tbase_priv::client::call(
                "service/update",
                tbase_priv::Request::Unit {
                    unit: "tbased.service".into(),
                    action: tbase_priv::UnitAction::Restart,
                },
                None,
                Duration::from_secs(60),
            )
            .map(|_| ())
            .map_err(|e| format!("restart tbased: {e}"));
        }
        let o = Command::new("systemctl")
            .args(["--user", "restart", "tbased.service"])
            .output()
            .map_err(|e| e.to_string())?;
        if o.status.success() {
            Ok(())
        } else {
            Err(format!(
                "systemctl restart tbased: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            ))
        }
    }
    fn healthy(&self, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        std::thread::sleep(Duration::from_millis(500));
        while Instant::now() < end {
            if probe(self.port) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        false
    }
    fn log(&self, line: &str) {
        eprintln!("{line}");
        let _ = std::fs::create_dir_all(&self.dir);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join("update.log"))
        {
            let _ = writeln!(f, "{} {line}", now_utc());
        }
    }
}

fn probe(port: u16) -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(500)) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    if s.write_all(b"GET / HTTP/1.0\r\nHost: localhost\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut buf = [0u8; 16];
    let n = s.read(&mut buf).unwrap_or(0);
    let head = String::from_utf8_lossy(&buf[..n]);
    head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.0 200")
}

/// One updater at a time (timer, console and CLI share the lock).
fn lock(dir: &std::path::Path) -> Result<std::fs::File, String> {
    use std::os::unix::io::AsRawFd;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("lock"))
        .map_err(|e| e.to_string())?;
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err("another update is running".into());
    }
    Ok(f)
}

fn describe(o: &Outcome) -> String {
    match o {
        Outcome::UpToDate(v) => format!("Up to date ({v})."),
        Outcome::Installed { from, to } => format!("Updated {from} -> {to}; the console answered 200. `trillium-base update rollback` goes back."),
        Outcome::RolledBack { to } => format!("Rolled back to {to}; the console answered 200."),
    }
}

pub fn run(args: &[&str], config_dir: &std::path::Path, port: u16) -> i32 {
    let mut source: Option<String> = None;
    let mut allow_http = false;
    let mut json = false;
    let mut cmd = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match *a {
            "--source" => source = it.next().map(|s| s.to_string()),
            "--allow-http" => allow_http = true,
            "--json" => json = true,
            other => cmd.push(other),
        }
    }
    if allow_http && source.is_none() {
        eprintln!("--allow-http only applies with an explicit --source (local test releases)");
        return 2;
    }
    let all = settings(config_dir);
    let s = all.updates.clone();
    let source = source.unwrap_or_else(|| s.source.clone());
    let dir = state_dir();
    let host = CurlHost {
        settings: all,
        allow_http,
        port,
        dir: dir.clone(),
    };
    let ctx = Ctx {
        bin_dir: bin_dir(),
        state_dir: dir.clone(),
        current_version: VERSION.to_string(),
        channel: s.channel.clone(),
        image_version: image_version(),
        keys: update::BUILTIN_KEYS.iter().map(|k| k.to_string()).collect(),
    };
    let report = |r: Result<String, String>| -> i32 {
        match r {
            Ok(m) => {
                println!("{m}");
                0
            }
            Err(e) => {
                eprintln!("update: {e}");
                1
            }
        }
    };
    match cmd.as_slice() {
        [] | ["status"] => {
            let st = update::State::load(&dir);
            let v = serde_json::json!({
                "version": VERSION, "image": image_version(), "settings": s, "state": st,
            });
            if json {
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            } else {
                println!(
                    "installed  {VERSION}{}",
                    image_version()
                        .map(|i| format!(" (image {i})"))
                        .unwrap_or_default()
                );
                println!(
                    "channel    {}   mode {}   window {}",
                    s.channel,
                    s.mode,
                    if s.window.is_empty() {
                        "any time"
                    } else {
                        &s.window
                    }
                );
                println!("source     {}", s.source);
                println!(
                    "available  {}",
                    st.available
                        .as_ref()
                        .map(|o| o.version.as_str())
                        .unwrap_or("—")
                );
                println!(
                    "checked    {}",
                    if st.last_check.is_empty() {
                        "never"
                    } else {
                        &st.last_check
                    }
                );
                if let Some(r) = &st.last_result {
                    println!(
                        "last       {} {} at {}: {}",
                        r.action,
                        if r.ok { "ok" } else { "FAILED" },
                        r.at,
                        r.message
                    );
                }
                println!("log        {}", dir.join("update.log").display());
            }
            0
        }
        ["check"] => report(
            lock(&dir)
                .and_then(|_l| update::check(&ctx, &source, &host, &now_utc()))
                .map(|o| match o {
                    Some(o) => format!(
                        "{} ({}) is available; installed {VERSION}.",
                        o.version, o.channel
                    ),
                    None => format!("Up to date ({VERSION})."),
                }),
        ),
        ["apply"] => report(
            lock(&dir)
                .and_then(|_l| update::apply(&ctx, &source, &host, false, &now_utc()))
                .map(|o| describe(&o)),
        ),
        ["rollback"] => report(
            lock(&dir)
                .and_then(|_l| update::rollback(&ctx, &host, &now_utc()))
                .map(|o| describe(&o)),
        ),
        ["auto"] => {
            // The timer's entry point: obeys mode and window.
            if s.mode == "off" {
                println!("Updates are off.");
                return 0;
            }
            match update::in_window(&s.window, local_minute_of_day()) {
                Ok(true) => {}
                Ok(false) => {
                    println!("Outside the update window ({}).", s.window);
                    return 0;
                }
                Err(e) => return report(Err(e)),
            }
            let _l = match lock(&dir) {
                Ok(l) => l,
                Err(e) => return report(Err(e)),
            };
            match update::check(&ctx, &source, &host, &now_utc()) {
                Ok(Some(o)) if s.mode == "automatic" => {
                    host.log(&format!("auto: installing {}", o.version));
                    report(update::apply(&ctx, &source, &host, false, &now_utc()).map(|o| describe(&o)))
                }
                Ok(Some(o)) => report(Ok(format!("{} is available (notify mode; install from Settings or `trillium-base update apply`).", o.version))),
                Ok(None) => report(Ok(format!("Up to date ({VERSION})."))),
                Err(e) => report(Err(e)),
            }
        }
        _ => {
            eprintln!("usage: trillium-base {USAGE}");
            2
        }
    }
}
