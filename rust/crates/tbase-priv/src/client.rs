// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Client side: one request per connection to tbase-privd.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use crate::{Envelope, Reply, Request, SOCKET};

/// A refusal or failure, with a stable class for the console ("denied", "input", "busy",
/// "auth", "share", "host", "mount", "unavailable", "other", ...).
#[derive(Debug, Clone, PartialEq)]
pub struct PrivError {
    pub class: String,
    pub error: String,
}

impl std::fmt::Display for PrivError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.error)
    }
}

/// Whether the privileged helper is installed on this unit.
pub fn available() -> bool {
    Path::new(SOCKET).exists()
}

/// Send one request and wait for the answer. An answer with "ok": false is an Err.
pub fn call(
    principal: &str,
    request: Request,
    secret: Option<&str>,
    timeout: Duration,
) -> Result<Reply, PrivError> {
    call_at(Path::new(SOCKET), principal, request, secret, timeout)
}

pub fn call_at(
    sock: &Path,
    principal: &str,
    request: Request,
    secret: Option<&str>,
    timeout: Duration,
) -> Result<Reply, PrivError> {
    let unavailable = |e: String| PrivError {
        class: "unavailable".into(),
        error: e,
    };
    let mut s = UnixStream::connect(sock).map_err(|e| {
        unavailable(format!("The privileged helper (tbase-privd) is not reachable at {}: {e}. Update the unit's software.", sock.display()))
    })?;
    s.set_write_timeout(Some(Duration::from_secs(10))).ok();
    s.set_read_timeout(Some(timeout)).ok();
    let env = Envelope {
        principal: principal.to_string(),
        request,
        secret: secret.map(|x| x.to_string()),
    };
    let mut line = serde_json::to_vec(&env).map_err(|e| unavailable(e.to_string()))?;
    line.push(b'\n');
    s.write_all(&line)
        .map_err(|e| unavailable(format!("tbase-privd: {e}")))?;
    s.shutdown(std::net::Shutdown::Write).ok();
    let mut buf = Vec::new();
    s.take(1 << 20)
        .read_to_end(&mut buf)
        .map_err(|e| unavailable(format!("tbase-privd: {e}")))?;
    let v: Reply = serde_json::from_slice(&buf)
        .map_err(|_| unavailable("tbase-privd gave no answer".into()))?;
    if v["ok"] == true {
        Ok(v)
    } else {
        Err(PrivError {
            class: v["class"].as_str().unwrap_or("other").to_string(),
            error: v["error"]
                .as_str()
                .unwrap_or("the privileged helper refused")
                .to_string(),
        })
    }
}
