// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! First-start questions (docs/first-run.md): `GET/POST /api/v1/firstrun`. The console shows a
//! welcome card the first time it is opened on a new unit; it asks for each network feature
//! one by one (cover art, artwork lookup, station directory, update checks, website links),
//! each pre-checked with today's default. The rules live in
//! `tbase_core::firstrun`.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};
use tbase_core::firstrun::{Answer, Answers, QUESTIONS};
use tbase_core::settings::Settings;

use crate::state::App;

type S = State<Arc<App>>;
type R = Result<Json<Value>, (StatusCode, Json<Value>)>;

fn bad(e: impl ToString) -> (StatusCode, Json<Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": e.to_string() })),
    )
}

fn ok(v: Value) -> R {
    Ok(Json(v))
}

/// UTC, RFC 3339, from the system clock.
fn now_utc() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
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
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

pub const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("GET", "/api/v1/firstrun", "First-start state: answered or not, the five questions with their defaults, the current switches"),
    ("POST", "/api/v1/firstrun", "Answer every question: {radio_art, artwork_lookup, radio_directory, firmware_release, web_links} = allow | not_now (409 once answered)"),
];

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/firstrun", get(get_state).post(post_answer))
}

fn view(s: &Settings) -> Value {
    let defaults = Answers::defaults();
    let n = &s.network;
    let questions: Vec<Value> = QUESTIONS
        .iter()
        .map(|q| json!({ "id": q.id, "text": q.text, "why": q.why, "default": defaults.get(q.id).map(|a| a.name()) }))
        .collect();
    json!({
        "done": s.firstrun.done,
        "how": s.firstrun.how,
        "at": s.firstrun.at,
        "questions": questions,
        "current": {
            "radio_art": n.radio_art,
            "artwork_lookup": n.artwork_lookup,
            "radio_directory": n.radio_directory,
            "firmware_release": n.firmware_release,
            "web_links": n.web_links,
            "updates_mode": s.updates.mode,
            "offline": n.offline,
        },
    })
}

async fn get_state(State(app): S) -> R {
    ok(view(&app.settings()))
}

/// Every question needs its own answer, "allow" or "not_now". `updates` is the beta.4 name
/// for `firmware_release` and is still read.
pub fn parse_body(b: &Value) -> Result<Answers, String> {
    let ids = tbase_core::firstrun::question_ids().join(", ");
    let obj = b
        .as_object()
        .ok_or_else(|| format!("send a JSON object with an answer for each of: {ids}"))?;
    for k in obj.keys() {
        if k != "updates" && Answers::defaults().get(k).is_none() {
            return Err(format!("unknown field {k:?}; expected {ids}"));
        }
    }
    if obj.contains_key("updates") && obj.contains_key("firmware_release") {
        return Err("send firmware_release or updates, not both".into());
    }
    let mut out = Answers::defaults();
    for id in tbase_core::firstrun::question_ids() {
        let key = if id == "firmware_release" && obj.contains_key("updates") {
            "updates"
        } else {
            id
        };
        let a = match obj.get(key) {
            Some(Value::String(v)) => Answer::parse(id, v)?,
            Some(_) => return Err(format!("{id} must be \"allow\" or \"not_now\"")),
            None => return Err(format!("{id} is missing: answer every question ({ids})")),
        };
        out.set(id, a);
    }
    Ok(out)
}

async fn post_answer(State(app): S, Json(b): Json<Value>) -> R {
    let ans = parse_body(&b).map_err(bad)?;
    if app.settings().firstrun.done {
        return Err((
            StatusCode::CONFLICT,
            Json(
                json!({ "error": "The first-start questions are already answered. Change them in Settings." }),
            ),
        ));
    }
    let now = now_utc();
    let (was, now_s) = app.answer_firstrun(&ans, &now).map_err(bad)?;
    let word = |a: Answer| {
        if a == Answer::Allow {
            "allowed"
        } else {
            "not now"
        }
    };
    app.event(
        "info",
        format!(
            "first start: cover art {}, artwork lookup {}, station directory {}, update checks {}, website links {}",
            word(ans.radio_art),
            word(ans.artwork_lookup),
            word(ans.radio_directory),
            word(ans.firmware_release),
            word(ans.web_links)
        ),
    );
    if (was.updates.mode == "off") != (now_s.updates.mode == "off") {
        crate::updates::sync_timer(now_s.updates.mode.clone());
    }
    ok(view(&now_s))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full(v: &str) -> Value {
        json!({"radio_art": v, "artwork_lookup": v, "radio_directory": v, "firmware_release": v, "web_links": v})
    }

    #[test]
    fn body_validation() {
        let a = parse_body(&json!({"radio_art": "allow", "artwork_lookup": "not_now", "radio_directory": "allow", "firmware_release": "not_now", "web_links": "allow"})).unwrap();
        assert_eq!(a.radio_art, Answer::Allow);
        assert_eq!(a.artwork_lookup, Answer::NotNow);
        assert_eq!(a.radio_directory, Answer::Allow);
        assert_eq!(a.firmware_release, Answer::NotNow);
        assert_eq!(a.web_links, Answer::Allow);
        let mut bad_value = full("allow");
        bad_value["radio_art"] = json!("yes");
        let mut not_text = full("allow");
        not_text["web_links"] = json!(true);
        let mut extra = full("allow");
        extra["extra"] = json!(1);
        let mut both = full("allow");
        both["updates"] = json!("allow");
        for (b, want) in [
            (json!({}), "radio_art is missing"),
            (json!({"radio_art": "allow"}), "artwork_lookup is missing"),
            (
                json!({"radio_art": "allow", "artwork_lookup": "allow", "radio_directory": "allow", "firmware_release": "allow"}),
                "web_links is missing",
            ),
            (bad_value, "radio_art must be"),
            (not_text, "web_links must be"),
            (extra, "unknown field"),
            (both, "not both"),
            (json!(["allow"]), "JSON object"),
        ] {
            let e = parse_body(&b).unwrap_err();
            assert!(e.contains(want), "{b}: {e}");
        }
    }

    #[test]
    fn every_question_needs_its_own_answer() {
        for id in tbase_core::firstrun::question_ids() {
            let mut b = full("allow");
            b.as_object_mut().unwrap().remove(id);
            let e = parse_body(&b).unwrap_err();
            assert!(e.contains(&format!("{id} is missing")), "{e}");
        }
    }

    #[test]
    fn the_beta4_updates_name_still_answers_the_update_question() {
        let a = parse_body(&json!({"radio_art": "allow", "artwork_lookup": "not_now", "radio_directory": "allow", "updates": "not-now", "web_links": "allow"})).unwrap();
        assert_eq!(a.firmware_release, Answer::NotNow);
    }

    #[test]
    fn clock_format() {
        let t = now_utc();
        assert_eq!(t.len(), 20, "{t}");
        assert!(
            t.starts_with("20") && t.ends_with('Z') && &t[10..11] == "T",
            "{t}"
        );
    }

    #[test]
    fn view_reports_questions_defaults_and_state() {
        let v = view(&Settings::fresh());
        assert_eq!(v["done"], false);
        let q = v["questions"].as_array().unwrap();
        let ids: Vec<&str> = q.iter().map(|x| x["id"].as_str().unwrap()).collect();
        assert_eq!(
            ids,
            [
                "radio_art",
                "artwork_lookup",
                "radio_directory",
                "firmware_release",
                "web_links"
            ]
        );
        let defaults: Vec<&str> = q.iter().map(|x| x["default"].as_str().unwrap()).collect();
        assert_eq!(
            defaults,
            ["allow", "not_now", "allow", "allow", "allow"],
            "today's defaults: directory and firmware checks are on"
        );
        assert!(q
            .iter()
            .all(|x| !x["text"].as_str().unwrap().is_empty()
                && !x["why"].as_str().unwrap().is_empty()));
        assert_eq!(
            v["current"]["radio_directory"], false,
            "nothing is on before the answers"
        );
        assert_eq!(v["current"]["web_links"], false);
        let m = view(&Settings::default());
        assert_eq!(m["done"], true);
        assert_eq!(m["how"], "migrated");
        assert_eq!(m["current"]["radio_directory"], true);
    }
}
