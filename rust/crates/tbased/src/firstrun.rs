// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! First-start questions (docs/first-run.md): `GET/POST /api/v1/firstrun`. The console shows a
//! welcome card the first time it is opened on a new unit; the answers turn the station
//! directory and the update checks on or leave them off. The rules live in
//! `tbase_core::firstrun`.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};
use tbase_core::firstrun::Answer;
use tbase_core::settings::Settings;

use crate::state::App;

type S = State<Arc<App>>;
type R = Result<Json<Value>, (StatusCode, Json<Value>)>;

fn bad(e: impl ToString) -> (StatusCode, Json<Value>) {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() })))
}

fn ok(v: Value) -> R {
    Ok(Json(v))
}

/// UTC, RFC 3339, from the system clock.
fn now_utc() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // civil-from-days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

pub const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("GET", "/api/v1/firstrun", "First-start state: answered or not, the two questions, the current switches"),
    ("POST", "/api/v1/firstrun", "Answer both questions: {radio_directory, updates} = allow | not_now (409 once answered)"),
];

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/firstrun", get(get_state).post(post_answer))
}

fn view(s: &Settings) -> Value {
    json!({
        "done": s.firstrun.done,
        "how": s.firstrun.how,
        "at": s.firstrun.at,
        "questions": [
            { "id": "radio_directory", "text": "Update the radio station directory from the internet?" },
            { "id": "updates", "text": "Check for Trillium Base software and firmware updates?" },
        ],
        "current": {
            "radio_directory": s.network.radio_directory,
            "firmware_release": s.network.firmware_release,
            "updates_mode": s.updates.mode,
            "offline": s.network.offline,
        },
    })
}

async fn get_state(State(app): S) -> R {
    ok(view(&app.settings()))
}

/// Both answers are required and must be "allow" or "not_now".
pub fn parse_body(b: &Value) -> Result<(Answer, Answer), String> {
    let obj = b.as_object().ok_or("send a JSON object: {\"radio_directory\": \"allow\", \"updates\": \"not_now\"}")?;
    for k in obj.keys() {
        if k != "radio_directory" && k != "updates" {
            return Err(format!("unknown field {k:?}; expected radio_directory and updates"));
        }
    }
    let get = |k: &str| -> Result<Answer, String> {
        match obj.get(k) {
            Some(Value::String(v)) => Answer::parse(k, v),
            Some(_) => Err(format!("{k} must be \"allow\" or \"not_now\"")),
            None => Err(format!("{k} is missing: answer both questions")),
        }
    };
    Ok((get("radio_directory")?, get("updates")?))
}

async fn post_answer(State(app): S, Json(b): Json<Value>) -> R {
    let (dir, upd) = parse_body(&b).map_err(bad)?;
    if app.settings().firstrun.done {
        return Err((StatusCode::CONFLICT, Json(json!({ "error": "The first-start questions are already answered. Change them in Settings." }))));
    }
    let now = now_utc();
    let (was, now_s) = app.answer_firstrun(dir, upd, &now).map_err(bad)?;
    app.event(
        "info",
        format!("first start: station directory {}, update checks {}", if now_s.network.radio_directory { "allowed" } else { "not now" }, if now_s.network.firmware_release { "allowed" } else { "not now" }),
    );
    if (was.updates.mode == "off") != (now_s.updates.mode == "off") {
        crate::updates::sync_timer(now_s.updates.mode.clone());
    }
    ok(view(&now_s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_validation() {
        assert_eq!(parse_body(&json!({"radio_directory": "allow", "updates": "not_now"})).unwrap(), (Answer::Allow, Answer::NotNow));
        for (b, want) in [
            (json!({}), "radio_directory is missing"),
            (json!({"radio_directory": "allow"}), "updates is missing"),
            (json!({"radio_directory": "yes", "updates": "allow"}), "radio_directory must be"),
            (json!({"radio_directory": true, "updates": "allow"}), "radio_directory must be"),
            (json!({"radio_directory": "allow", "updates": 1}), "updates must be"),
            (json!({"radio_directory": "allow", "updates": "allow", "extra": 1}), "unknown field"),
            (json!(["allow"]), "JSON object"),
        ] {
            let e = parse_body(&b).unwrap_err();
            assert!(e.contains(want), "{b}: {e}");
        }
    }

    #[test]
    fn clock_format() {
        let t = now_utc();
        assert_eq!(t.len(), 20, "{t}");
        assert!(t.starts_with("20") && t.ends_with('Z') && &t[10..11] == "T", "{t}");
    }

    #[test]
    fn view_reports_questions_and_state() {
        let v = view(&Settings::fresh());
        assert_eq!(v["done"], false);
        assert_eq!(v["questions"].as_array().unwrap().len(), 2);
        assert_eq!(v["questions"][0]["text"], "Update the radio station directory from the internet?");
        assert_eq!(v["current"]["radio_directory"], false);
        let m = view(&Settings::default());
        assert_eq!(m["done"], true);
        assert_eq!(m["how"], "migrated");
    }
}
