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
    (
        "GET",
        "/api/v1/system/update/status",
        "A/B system update: running version and slot, and the progress of an update",
    ),
    (
        "POST",
        "/api/v1/system/update/check",
        "Verify the signed system release in the update inbox {allow_downgrade}; writes no slot",
    ),
    (
        "POST",
        "/api/v1/system/update/apply",
        "Write the checked release {version, sha256} into the idle slot",
    ),
    (
        "POST",
        "/api/v1/system/update/try",
        "Restart once into the slot just written; it becomes the normal start only if the console comes up there",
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

#[derive(Deserialize)]
struct CheckBody {
    #[serde(default)]
    allow_downgrade: bool,
}

#[derive(Deserialize)]
struct ApplyBody {
    version: String,
    sha256: String,
    #[serde(default)]
    allow_downgrade: bool,
}

async fn update_status() -> R {
    install(Capability::View, Request::SystemUpdateStatus).await
}

async fn update_check(Json(b): Json<CheckBody>) -> R {
    install(
        Capability::Update,
        Request::SystemUpdateCheck {
            allow_downgrade: b.allow_downgrade,
        },
    )
    .await
}

async fn update_apply(Json(b): Json<ApplyBody>) -> R {
    install(
        Capability::Update,
        Request::SystemUpdateApply {
            version: b.version,
            sha256: b.sha256,
            allow_downgrade: b.allow_downgrade,
        },
    )
    .await
}

async fn update_try() -> R {
    install(Capability::Update, Request::SystemUpdateTry).await
}

#[derive(Deserialize)]
struct NameBody {
    name: String,
}

/// Rename the unit. The name is also its address (`<name>.local`), so a browser that opened
/// the console by the old name has to move to the new one.
async fn set_name(Json(b): Json<NameBody>) -> R {
    let name = b.name.trim().to_ascii_lowercase();
    install(Capability::Update, Request::SetHostname { name }).await
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/system/drives", get(drives))
        .route("/system/name", post(set_name))
        .route("/system/install/plan", post(install_plan))
        .route("/system/install/arm", post(install_arm))
        .route("/system/install/status", get(install_status))
        .route("/system/install/cancel", post(install_cancel))
        .route("/system/install/restart", post(install_restart))
        .route("/system/update/status", get(update_status))
        .route("/system/update/check", post(update_check))
        .route("/system/update/apply", post(update_apply))
        .route("/system/update/try", post(update_try))
}
