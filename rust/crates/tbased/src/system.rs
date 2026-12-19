// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! System drive (docs/system-drive.md): the read-only report behind Settings, System drive
//! and `trillium-base system drives`, and the NVMe install (plan, arm, progress, restart).
//! tbase-privd does the work as root (SMART, the bootloader, partitioning); the console only
//! relays. Erasing a drive also needs a press of the unit's power button, which tbase-privd
//! waits for itself, so a console token alone cannot start an install.

use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tbase_core::authz::Capability;
use tbase_priv::Request;

use crate::state::App;

pub const ENDPOINTS: &[(&str, &str, &str)] = &[
    (
        "GET",
        "/api/v1/system/drives",
        "System drive report: boot source, bootloader settings, every disk with partitions, NVMe PCIe link, SMART health and an install verdict (read-only)",
    ),
    (
        "POST",
        "/api/v1/system/install/plan",
        "Install plan for an NVMe drive {drive_id}: A/B partitions, what is erased, bootloader changes and the plan hash (writes nothing)",
    ),
    (
        "POST",
        "/api/v1/system/install/arm",
        "Arm the install {drive_id, plan_hash, erase_confirmed}; it starts only after the unit's power button is pressed within 60 s",
    ),
    (
        "GET",
        "/api/v1/system/install/status",
        "Install progress: waiting for the button, each step, done or failed",
    ),
    (
        "POST",
        "/api/v1/system/install/cancel",
        "Cancel an install that is still waiting for the power button",
    ),
    (
        "POST",
        "/api/v1/system/install/restart",
        "Restart onto the NVMe drive after a finished install",
    ),
];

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

/// One install request to tbase-privd, off the async runtime.
async fn install(what: Capability, req: Request) -> R {
    let r = tokio::task::spawn_blocking(move || {
        crate::privops::call_classed(what, req, None, Duration::from_secs(90))
    })
    .await
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
    })?;
    match r {
        Ok(v) => Ok(Json(v)),
        Err(e) => {
            let code = match e.class.as_str() {
                "denied" | "input" => StatusCode::CONFLICT,
                "busy" => StatusCode::TOO_MANY_REQUESTS,
                _ => StatusCode::SERVICE_UNAVAILABLE,
            };
            Err((code, Json(json!({ "error": e.error, "class": e.class }))))
        }
    }
}

#[derive(Deserialize)]
struct PlanBody {
    drive_id: String,
}

#[derive(Deserialize)]
struct ArmBody {
    drive_id: String,
    plan_hash: String,
    #[serde(default)]
    erase_confirmed: bool,
}

async fn install_plan(Json(b): Json<PlanBody>) -> R {
    install(
        Capability::View,
        Request::InstallPlan {
            drive_id: b.drive_id,
        },
    )
    .await
}

async fn install_arm(Json(b): Json<ArmBody>) -> R {
    install(
        Capability::Update,
        Request::InstallArm {
            drive_id: b.drive_id,
            plan_hash: b.plan_hash,
            erase_confirmed: b.erase_confirmed,
        },
    )
    .await
}

async fn install_status() -> R {
    install(Capability::View, Request::InstallStatus).await
}

async fn install_cancel() -> R {
    install(Capability::Update, Request::InstallCancel).await
}

async fn install_restart() -> R {
    install(Capability::Update, Request::InstallRestart).await
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/system/drives", get(drives))
        .route("/system/install/plan", post(install_plan))
        .route("/system/install/arm", post(install_arm))
        .route("/system/install/status", get(install_status))
        .route("/system/install/cancel", post(install_cancel))
        .route("/system/install/restart", post(install_restart))
}
