// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! System drive (docs/system-drive.md): the read-only report behind Settings, System drive
//! and `trillium-base system drives`. tbase-privd gathers it as root (SMART and the
//! bootloader need root); the console only relays it.

use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};
use tbase_core::authz::Capability;
use tbase_priv::Request;

use crate::state::App;

pub const ENDPOINTS: &[(&str, &str, &str)] = &[(
    "GET",
    "/api/v1/system/drives",
    "System drive report: boot source, bootloader settings, every disk with partitions, NVMe PCIe link, SMART health and an install verdict (read-only)",
)];

type R = Result<Json<Value>, (StatusCode, Json<Value>)>;

fn report() -> Result<Value, (StatusCode, Json<Value>)> {
    match crate::privops::call_classed(
        Capability::View,
        Request::SystemInspect,
        None,
        Duration::from_secs(90),
    ) {
        Ok(mut v) => Ok(v["report"].take()),
        Err(e) => Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": e.error, "class": e.class })),
        )),
    }
}

async fn drives() -> R {
    tokio::task::spawn_blocking(report)
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e.to_string() })),
            )
        })?
        .map(Json)
}

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/system/drives", get(drives))
}
