// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Console apps: pages that plug into Trillium Console through their manifest's `[console]`
//! section (docs/app-manager.md, docs/spoken-player.md). Built-in apps carry their manifest
//! in the binary; a manifest with the same id in an apps.d directory replaces it. Which apps
//! are on is unit-local state (`console-apps.toml`); a disabled app has no nav entry, no page
//! and no API (its routes answer 404).

use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock, RwLock};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tbase_core::apps::Manifest;

use crate::state::App;

const BUILTIN: &[&str] = &[
    include_str!("../../../../etc/trillium/apps.d/spoken.toml"),
    include_str!("../../../../etc/trillium/apps.d/pods.toml"),
];

#[derive(Debug, Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    enabled: BTreeSet<String>,
    #[serde(default)]
    disabled: BTreeSet<String>,
}

struct Reg {
    manifests: Vec<(Manifest, bool)>,
    saved: RwLock<Saved>,
    path: std::path::PathBuf,
}

static REG: OnceLock<Arc<Reg>> = OnceLock::new();

fn dirs() -> Vec<std::path::PathBuf> {
    let mut v = vec![
        std::path::PathBuf::from("/etc/trillium/apps.d"),
        std::path::PathBuf::from("/usr/share/trillium/apps.d"),
    ];
    if let Some(h) = std::env::var_os("HOME") {
        v.push(std::path::PathBuf::from(h).join(".config/trillium-base/apps.d"));
    }
    v
}

pub fn init(app: &App) {
    let mut manifests: Vec<(Manifest, bool)> = BUILTIN
        .iter()
        .filter_map(|t| Manifest::parse(t).ok())
        .filter(|m| m.console.is_some())
        .map(|m| (m, true))
        .collect();
    for d in dirs() {
        for m in tbase_core::apps::load_dir(&d)
            .into_iter()
            .flatten()
            .map(|(_, m)| m)
        {
            if m.console.is_none() {
                continue;
            }
            manifests.retain(|(x, _)| x.app.id != m.app.id);
            manifests.push((m, false));
        }
    }
    manifests.sort_by_key(|(m, _)| {
        (
            m.console.as_ref().map(|c| c.order).unwrap_or(0),
            m.app.id.clone(),
        )
    });
    let path = app.paths.config.join("console-apps.toml");
    let saved = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default();
    let _ = REG.set(Arc::new(Reg {
        manifests,
        saved: RwLock::new(saved),
        path,
    }));
}

/// Is a console app (by id) present and switched on?
pub fn enabled(id: &str) -> bool {
    let Some(r) = REG.get() else { return false };
    let Some((m, _)) = r.manifests.iter().find(|(m, _)| m.app.id == id) else {
        return false;
    };
    let s = r.saved.read().unwrap();
    if s.disabled.contains(id) {
        return false;
    }
    s.enabled.contains(id) || m.console.as_ref().is_some_and(|c| c.default_enabled)
}

fn list() -> Value {
    let Some(r) = REG.get() else {
        return json!({ "apps": [] });
    };
    let apps: Vec<Value> = r
        .manifests
        .iter()
        .map(|(m, builtin)| {
            let c = m.console.as_ref().unwrap();
            json!({
                "id": m.app.id, "name": m.app.name, "version": m.app.version, "license": m.app.license,
                "summary": m.app.summary, "kind": m.app.kind, "builtin": builtin,
                "page": c.page, "nav": c.nav, "icon": c.icon, "script": c.script, "style": c.style,
                "api": c.api, "order": c.order, "enabled": enabled(&m.app.id),
            })
        })
        .collect();
    json!({ "apps": apps })
}

#[derive(Deserialize)]
struct Toggle {
    enabled: bool,
}

async fn get_list() -> Json<Value> {
    Json(list())
}

async fn set(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(b): Json<Toggle>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let Some(r) = REG.get() else {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "not ready" })),
        ));
    };
    if !r.manifests.iter().any(|(m, _)| m.app.id == id) {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "no such console app" })),
        ));
    }
    {
        let mut s = r.saved.write().unwrap();
        if b.enabled {
            s.disabled.remove(&id);
            s.enabled.insert(id.clone());
        } else {
            s.enabled.remove(&id);
            s.disabled.insert(id.clone());
        }
        let text = toml::to_string(&*s).unwrap_or_default();
        crate::paths::write_atomic(&r.path, text.as_bytes()).map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e.to_string() })),
            )
        })?;
    }
    if !b.enabled && id == "spoken" {
        crate::spoken::on_disabled();
    }
    app.event(
        "info",
        format!(
            "console app {id} {}",
            if b.enabled { "enabled" } else { "disabled" }
        ),
    );
    Ok(Json(list()))
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/apps/console", get(get_list))
        .route("/apps/console/{id}", put(set))
}
