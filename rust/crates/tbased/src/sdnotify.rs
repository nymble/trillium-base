// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! systemd service notification (`sd_notify`) without a library, plus the liveness watchdog.
//!
//! * `READY=1` goes out once the console's HTTP listener is bound (`Type=notify`).
//! * `WATCHDOG=1` goes out from a Tokio task on the real async runtime, and only after a
//!   liveness check passes: the console answers `GET /api/v1/info` over loopback and the
//!   shared `App` state can be locked. If either stalls, the keep-alive is withheld and systemd
//!   restarts `tbased` after `WatchdogSec` (audio graph and the Pi itself are untouched).
//! * With no `NOTIFY_SOCKET` (a shell, a test, a non-systemd host) every call is a no-op.

use std::sync::Arc;
use std::time::Duration;

use crate::state::App;

/// The keep-alive datagram. Its presence in a binary also marks that build as notify-capable
/// (the recovery rollback checks `.prev` for it before swapping under `Type=notify`).
pub const WATCHDOG_MSG: &str = "WATCHDOG=1";

/// `KEY=VALUE` lines as systemd expects them; newlines inside a value are flattened.
pub fn message(fields: &[(&str, &str)]) -> String {
    let mut s = String::new();
    for (k, v) in fields {
        s.push_str(k);
        s.push('=');
        s.push_str(&v.replace('\n', " "));
        s.push('\n');
    }
    s
}

/// How often to send `WATCHDOG=1`: half of `WATCHDOG_USEC`, when the watchdog is meant for
/// this process (`WATCHDOG_PID` unset or equal to ours). `None` turns the watchdog off.
pub fn watchdog_interval(usec: Option<&str>, pid: Option<&str>, me: u32) -> Option<Duration> {
    let usec: u64 = usec?.trim().parse().ok()?;
    if usec == 0 {
        return None;
    }
    if let Some(p) = pid {
        if p.trim().parse::<u32>().ok()? != me {
            return None;
        }
    }
    Some(Duration::from_micros(usec / 2).max(Duration::from_millis(500)))
}

/// Send one notification to `$NOTIFY_SOCKET`. Returns false when there is nowhere to send it.
pub fn notify(msg: &str) -> bool {
    match std::env::var("NOTIFY_SOCKET") {
        Ok(sock) if !sock.is_empty() => send_to(&sock, msg).is_ok(),
        _ => false,
    }
}

#[cfg(unix)]
fn send_to(sock: &str, msg: &str) -> std::io::Result<()> {
    use std::os::unix::net::UnixDatagram;
    let s = UnixDatagram::unbound()?;
    if let Some(name) = sock.strip_prefix('@') {
        #[cfg(target_os = "linux")]
        {
            use std::os::linux::net::SocketAddrExt;
            let addr = std::os::unix::net::SocketAddr::from_abstract_name(name.as_bytes())?;
            s.send_to_addr(msg.as_bytes(), &addr)?;
            return Ok(());
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = name;
            return Err(std::io::Error::other("abstract sockets need Linux"));
        }
    }
    s.send_to(msg.as_bytes(), sock)?;
    Ok(())
}

#[cfg(not(unix))]
fn send_to(_sock: &str, _msg: &str) -> std::io::Result<()> {
    Ok(())
}

/// True when systemd started this process (so an exit is followed by a restart).
pub fn under_systemd() -> bool {
    std::env::var_os("INVOCATION_ID").is_some() || std::env::var_os("NOTIFY_SOCKET").is_some()
}

/// Loopback probe of the console's own HTTP server. Blocking; run off the runtime.
fn probe_http(port: u16, timeout: Duration) -> Result<(), String> {
    use std::io::{Read, Write};
    let addrs = [
        std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        std::net::SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, port)),
    ];
    let mut last = String::from("no address");
    for a in addrs {
        match std::net::TcpStream::connect_timeout(&a, timeout) {
            Ok(mut s) => {
                let _ = s.set_read_timeout(Some(timeout));
                let _ = s.set_write_timeout(Some(timeout));
                s.write_all(
                    b"GET /api/v1/info HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
                )
                .map_err(|e| e.to_string())?;
                let mut head = [0u8; 12];
                s.read_exact(&mut head)
                    .map_err(|e| format!("no reply: {e}"))?;
                return if head.starts_with(b"HTTP/1.1 200") {
                    Ok(())
                } else {
                    Err(format!("reply {}", String::from_utf8_lossy(&head)))
                };
            }
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!("connect: {last}"))
}

/// Start the watchdog task when systemd asked for one. Call after the listener is bound.
pub fn spawn_watchdog(app: Arc<App>, port: u16) {
    let Some(period) = watchdog_interval(
        std::env::var("WATCHDOG_USEC").ok().as_deref(),
        std::env::var("WATCHDOG_PID").ok().as_deref(),
        std::process::id(),
    ) else {
        return;
    };
    let limit = (period / 2).clamp(Duration::from_secs(1), Duration::from_secs(5));
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(period);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // At most one state probe in flight: a deadlocked lock must not pile up threads.
        let mut state_probe: Option<tokio::task::JoinHandle<()>> = None;
        let mut failing = false;
        loop {
            tick.tick().await;
            let verdict = check(&app, port, limit, &mut state_probe).await;
            match verdict {
                Ok(()) => {
                    notify(WATCHDOG_MSG);
                    if failing {
                        eprintln!("[info] watchdog: console healthy again");
                        failing = false;
                    }
                }
                Err(why) => {
                    // eprintln, not app.event: the event log shares the lock being checked.
                    eprintln!("[warn] watchdog: {why}; keep-alive withheld");
                    failing = true;
                }
            }
        }
    });
}

async fn check(
    app: &Arc<App>,
    port: u16,
    limit: Duration,
    state_probe: &mut Option<tokio::task::JoinHandle<()>>,
) -> Result<(), String> {
    if let Some(h) = state_probe.as_ref() {
        if !h.is_finished() {
            return Err("App state lock still held since the last check".into());
        }
    }
    let a = app.clone();
    let mut h = tokio::task::spawn_blocking(move || {
        let _ = a.settings();
        let _ = a.token.read().map(|t| t.len());
    });
    if tokio::time::timeout(limit, &mut h).await.is_err() {
        *state_probe = Some(h);
        return Err(format!(
            "App state lock not free within {} ms",
            limit.as_millis()
        ));
    }
    *state_probe = None;
    match tokio::time::timeout(
        limit + Duration::from_millis(500),
        tokio::task::spawn_blocking(move || probe_http(port, limit)),
    )
    .await
    {
        Ok(Ok(Ok(()))) => Ok(()),
        Ok(Ok(Err(e))) => Err(format!("console HTTP probe failed: {e}")),
        Ok(Err(e)) => Err(format!("console HTTP probe task: {e}")),
        Err(_) => Err("console HTTP probe timed out".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_messages() {
        assert_eq!(message(&[("READY", "1")]), "READY=1\n");
        assert_eq!(
            message(&[("READY", "1"), ("STATUS", "console on\nport 8410")]),
            "READY=1\nSTATUS=console on port 8410\n"
        );
        assert_eq!(message(&[]), "");
    }

    #[test]
    fn watchdog_interval_parsing() {
        assert_eq!(
            watchdog_interval(Some("30000000"), None, 7),
            Some(Duration::from_secs(15))
        );
        assert_eq!(
            watchdog_interval(Some("30000000"), Some("7"), 7),
            Some(Duration::from_secs(15))
        );
        assert_eq!(watchdog_interval(Some("30000000"), Some("8"), 7), None);
        assert_eq!(watchdog_interval(Some("0"), None, 7), None);
        assert_eq!(watchdog_interval(Some("junk"), None, 7), None);
        assert_eq!(watchdog_interval(None, None, 7), None);
        assert_eq!(
            watchdog_interval(Some("100"), None, 7),
            Some(Duration::from_millis(500)),
            "floor keeps a tiny WatchdogSec from spinning"
        );
    }

    #[cfg(unix)]
    #[test]
    fn sends_to_a_datagram_socket() {
        use std::os::unix::net::UnixDatagram;
        let dir = std::env::temp_dir().join(format!("tb-sdn-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("notify");
        let _ = std::fs::remove_file(&path);
        let rx = UnixDatagram::bind(&path).unwrap();
        send_to(path.to_str().unwrap(), &message(&[("READY", "1")])).unwrap();
        let mut buf = [0u8; 64];
        let n = rx.recv(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"READY=1\n");
        assert!(send_to(dir.join("missing").to_str().unwrap(), "X=1\n").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn http_probe_reports_a_dead_port() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l);
        assert!(probe_http(port, Duration::from_millis(300)).is_err());
    }
}
