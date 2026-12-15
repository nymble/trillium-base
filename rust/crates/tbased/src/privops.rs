// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Privileged operations: the console never uses sudo. Each operation is checked at the
//! authorization check point (tbase_core::authz) and then sent to tbase-privd as one typed
//! request (tbase_priv). See docs/assurance/privilege-separation.md.

use std::time::Duration;

use serde_json::Value;
use tbase_core::authz::{authorize, Capability, Principal};
use tbase_priv::{client, Request, StorageCmd, UnitAction};

/// Send one privileged request on behalf of the console. Err is a readable message.
pub fn call(
    what: Capability,
    request: Request,
    secret: Option<&str>,
    timeout: Duration,
) -> Result<Value, String> {
    call_classed(what, request, secret, timeout).map_err(|e| e.error)
}

/// Like call, keeping the failure class ("denied", "busy", "auth", ...).
pub fn call_classed(
    what: Capability,
    request: Request,
    secret: Option<&str>,
    timeout: Duration,
) -> Result<Value, client::PrivError> {
    // Background work and request handlers both act as the console's service principal
    // here; the requesting client was already authorized at the API gate. When sessions
    // carry a key id, it is passed through to this point and on to the audit record.
    let who = Principal::service();
    authorize(&who, what).map_err(|d| client::PrivError {
        class: "denied".into(),
        error: d.reason,
    })?;
    client::call(&who.audit_id(), request, secret, timeout)
}

/// Start/stop/enable/disable one allow-listed system unit.
pub fn unit(unit: &str, action: UnitAction) -> Result<String, String> {
    call(
        Capability::ManageServices,
        Request::Unit {
            unit: unit.into(),
            action,
        },
        None,
        Duration::from_secs(60),
    )
    .map(|v| v["output"].as_str().unwrap_or_default().to_string())
}

/// Drive manager helper (tbase-storage-helper through tbase-privd).
pub fn storage(cmd: StorageCmd) -> Result<Value, String> {
    let t = Duration::from_secs(cmd.timeout_secs() + 30);
    call(Capability::ManageStorage, Request::Storage { cmd }, None, t)
}
