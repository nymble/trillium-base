// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! CVE gate policy and VEX validation.
//!
//! A scanner finding is suppressed only by a VEX statement that names the vulnerability
//! and the affected component, gives a status and (for `not_affected`) a justification,
//! and records who reviewed it, the evidence, and a `review_by` date. Expired or
//! incomplete statements are rejected, so "associated but not relevant" findings are
//! recorded and re-reviewed instead of ignored ad hoc.
//!
//! The policy (`security/cve-gate.toml`) and the VEX document
//! (`security/vex.openvex.json`, OpenVEX) are plain files, so other repositories can
//! reuse the same validator. See `docs/assurance/first-product-security-process.md`.

use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
pub struct Policy {
    pub schema: u32,
    /// `report` never fails the build; `enforce` fails on policy breaches.
    #[serde(default = "report")]
    pub mode: String,
    #[serde(default)]
    pub fail_on: FailOn,
    #[serde(default)]
    pub vex: VexRules,
}

fn report() -> String {
    "report".into()
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct FailOn {
    pub kev: bool,
    pub critical_with_fix: bool,
    pub high_with_fix: bool,
    pub rust_advisory: bool,
    pub expired_vex: bool,
    pub invalid_vex: bool,
}

impl Default for FailOn {
    fn default() -> Self {
        FailOn {
            kev: true,
            critical_with_fix: true,
            high_with_fix: true,
            rust_advisory: true,
            expired_vex: true,
            invalid_vex: true,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct VexRules {
    pub require_justification: bool,
    pub require_component: bool,
    pub require_reviewer_role: bool,
    pub require_evidence: bool,
    pub require_review_by: bool,
    /// Longest allowed time between review date and `review_by`, in days.
    pub max_review_days: u32,
}

impl Default for VexRules {
    fn default() -> Self {
        VexRules {
            require_justification: true,
            require_component: true,
            require_reviewer_role: true,
            require_evidence: true,
            require_review_by: true,
            max_review_days: 180,
        }
    }
}

pub fn parse_policy(text: &str) -> Result<Policy, String> {
    let p: Policy = toml::from_str(text).map_err(|e| format!("policy: {e}"))?;
    if p.schema != 1 {
        return Err(format!("policy: unsupported schema {}", p.schema));
    }
    if !matches!(p.mode.as_str(), "report" | "enforce") {
        return Err(format!(
            "policy: mode must be report or enforce, not {:?}",
            p.mode
        ));
    }
    Ok(p)
}

/// Days since 1970-01-01 for a `YYYY-MM-DD` date (proleptic Gregorian).
pub fn parse_date(s: &str) -> Option<i64> {
    let s = s.get(..10)?;
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let y: i64 = s[0..4].parse().ok()?;
    let m: i64 = s[5..7].parse().ok()?;
    let d: i64 = s[8..10].parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146097 + doe - 719468)
}

pub fn today_utc() -> i64 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    secs.div_euclid(86400)
}

const STATUSES: &[&str] = &["not_affected", "affected", "fixed", "under_investigation"];
const JUSTIFICATIONS: &[&str] = &[
    "component_not_present",
    "vulnerable_code_not_present",
    "vulnerable_code_not_in_execute_path",
    "vulnerable_code_cannot_be_controlled_by_adversary",
    "inline_mitigations_already_exist",
];

#[derive(Debug, Default)]
pub struct VexReport {
    pub statements: usize,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub expired: usize,
}

fn s<'a>(v: &'a serde_json::Value, k: &str) -> Option<&'a str> {
    v.get(k)
        .and_then(|x| x.as_str())
        .filter(|x| !x.trim().is_empty())
}

/// Validate an OpenVEX document against the policy. `today` is days since the epoch.
pub fn validate_vex(text: &str, policy: &Policy, today: i64) -> Result<VexReport, String> {
    let doc: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("vex: not valid JSON: {e}"))?;
    let mut r = VexReport::default();
    let ctx = s(&doc, "@context").unwrap_or("");
    if !ctx.starts_with("https://openvex.dev/ns/") {
        r.errors
            .push("vex: @context must be an OpenVEX namespace".into());
    }
    for k in ["@id", "author", "timestamp"] {
        if s(&doc, k).is_none() {
            r.errors.push(format!("vex: missing {k}"));
        }
    }
    let Some(stmts) = doc.get("statements").and_then(|x| x.as_array()) else {
        r.errors.push("vex: missing statements array".into());
        return Ok(r);
    };
    r.statements = stmts.len();
    for (i, st) in stmts.iter().enumerate() {
        let vuln = st
            .get("vulnerability")
            .and_then(|v| s(v, "name").or_else(|| s(v, "@id")))
            .unwrap_or("");
        let label = if vuln.is_empty() {
            format!("statement {}", i + 1)
        } else {
            vuln.to_string()
        };
        if vuln.is_empty() {
            r.errors
                .push(format!("{label}: missing vulnerability name"));
        }
        let status = s(st, "status").unwrap_or("");
        if !STATUSES.contains(&status) {
            r.errors.push(format!(
                "{label}: status {status:?} is not one of {STATUSES:?}"
            ));
        }
        if status == "not_affected" && policy.vex.require_justification {
            match s(st, "justification") {
                None if s(st, "impact_statement").is_none() => r.errors.push(format!(
                    "{label}: not_affected needs a justification or impact_statement"
                )),
                None => r.warnings.push(format!(
                    "{label}: not_affected uses impact_statement without a justification label"
                )),
                Some(j) if !JUSTIFICATIONS.contains(&j) => r
                    .errors
                    .push(format!("{label}: unknown justification {j:?}")),
                Some(_) => {}
            }
        }
        if status == "affected" && s(st, "action_statement").is_none() {
            r.errors
                .push(format!("{label}: affected needs an action_statement"));
        }
        if policy.vex.require_component {
            let products = st.get("products").and_then(|p| p.as_array());
            let ok = products.is_some_and(|ps| {
                !ps.is_empty()
                    && ps.iter().all(|p| {
                        let id = p.as_str().or_else(|| s(p, "@id")).unwrap_or("");
                        // a component with a version: pkg:...@version, or a subcomponent with one
                        let sub = p
                            .get("subcomponents")
                            .and_then(|x| x.as_array())
                            .is_some_and(|xs| {
                                xs.iter().any(|x| {
                                    x.as_str()
                                        .or_else(|| s(x, "@id"))
                                        .is_some_and(|i| i.contains('@'))
                                })
                            });
                        (!id.is_empty() && id.contains('@')) || sub
                    })
            });
            if !ok {
                r.errors.push(format!(
                    "{label}: products must name the component with a version (pkg:...@version)"
                ));
            }
        }
        let review = st.get("x_review");
        let field = |k: &str| review.and_then(|x| s(x, k));
        if policy.vex.require_reviewer_role && field("reviewer_role").is_none() {
            r.errors
                .push(format!("{label}: x_review.reviewer_role is required"));
        }
        if policy.vex.require_evidence && field("evidence").is_none() {
            r.errors
                .push(format!("{label}: x_review.evidence is required"));
        }
        if policy.vex.require_review_by {
            match field("review_by").and_then(parse_date) {
                None => r.errors.push(format!(
                    "{label}: x_review.review_by (YYYY-MM-DD) is required"
                )),
                Some(rb) => {
                    if rb < today {
                        r.expired += 1;
                        r.errors.push(format!(
                            "{label}: review_by {} has passed; re-review the statement",
                            field("review_by").unwrap_or("")
                        ));
                    }
                    if let Some(rd) = field("reviewed_on").and_then(parse_date) {
                        if rb - rd > policy.vex.max_review_days as i64 {
                            r.errors.push(format!(
                                "{label}: review_by is more than {} days after reviewed_on",
                                policy.vex.max_review_days
                            ));
                        }
                    } else {
                        r.errors.push(format!(
                            "{label}: x_review.reviewed_on (YYYY-MM-DD) is required"
                        ));
                    }
                }
            }
        }
    }
    Ok(r)
}

#[derive(Clone, Debug, Deserialize)]
struct DenyFile {
    #[serde(default)]
    advisories: DenyAdvisories,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct DenyAdvisories {
    #[serde(default)]
    ignore: Vec<toml::Value>,
}

/// Every cargo-deny advisory ignore must carry a `review-by: YYYY-MM-DD` date in the
/// comment lines directly above it, and that date must not have passed.
pub fn check_deny_ignores(text: &str, today: i64) -> Vec<String> {
    let mut errs = vec![];
    let parsed: DenyFile = match toml::from_str(text) {
        Ok(p) => p,
        Err(e) => return vec![format!("deny.toml: {e}")],
    };
    let lines: Vec<&str> = text.lines().collect();
    for entry in &parsed.advisories.ignore {
        let id = match entry {
            toml::Value::String(id) => id.clone(),
            toml::Value::Table(t) => t
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            _ => String::new(),
        };
        // find the line holding this id inside the ignore list
        let Some(idx) = lines.iter().position(|l| {
            let t = l.trim_start();
            !t.starts_with('#') && l.contains(&format!("\"{id}\""))
        }) else {
            errs.push(format!("deny.toml: cannot locate ignore {id}"));
            continue;
        };
        let mut review_by = None;
        let mut j = idx;
        while j > 0 {
            let prev = lines[j - 1].trim_start();
            if !prev.starts_with('#') {
                break;
            }
            if let Some(p) = prev.find("review-by:") {
                review_by = prev[p + "review-by:".len()..]
                    .split_whitespace()
                    .next()
                    .map(|x| x.to_string());
                break;
            }
            j -= 1;
        }
        match review_by.as_deref().and_then(parse_date) {
            None => errs.push(format!(
                "deny.toml: ignore {id} has no 'review-by: YYYY-MM-DD' comment above it"
            )),
            Some(d) if d < today => errs.push(format!(
                "deny.toml: ignore {id} review-by {} has passed",
                review_by.unwrap_or_default()
            )),
            Some(_) => {}
        }
    }
    errs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> Policy {
        parse_policy("schema = 1\nmode = \"report\"\n").unwrap()
    }

    fn doc(extra: &str, review_by: &str) -> String {
        format!(
            r#"{{"@context":"https://openvex.dev/ns/v0.2.0","@id":"https://example.invalid/vex/1","author":"product security","timestamp":"2026-12-19T00:00:00Z","version":1,
            "statements":[{{"vulnerability":{{"name":"RUSTSEC-0000-0000"}},"products":[{{"@id":"pkg:cargo/example@1.0.0"}}],
            "status":"not_affected"{extra},"x_review":{{"reviewer_role":"product security reviewer","evidence":"docs/example.md","reviewed_on":"2026-12-19","review_by":"{review_by}"}}}}]}}"#
        )
    }

    #[test]
    fn dates() {
        assert_eq!(parse_date("1970-01-01"), Some(0));
        assert_eq!(
            parse_date("2000-03-01").unwrap() - parse_date("2000-02-28").unwrap(),
            2
        );
        assert_eq!(
            parse_date("2026-12-20").unwrap() - parse_date("2026-12-19").unwrap(),
            1
        );
        assert_eq!(parse_date("2026/12/19"), None);
    }

    #[test]
    fn valid_statement_passes() {
        let t = parse_date("2026-12-19").unwrap();
        let r = validate_vex(
            &doc(
                r#","justification":"vulnerable_code_not_in_execute_path""#,
                "2027-03-19",
            ),
            &policy(),
            t,
        )
        .unwrap();
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(r.statements, 1);
    }

    #[test]
    fn expired_statement_is_rejected() {
        let t = parse_date("2026-12-19").unwrap();
        let r = validate_vex(
            &doc(r#","justification":"component_not_present""#, "2026-12-18"),
            &policy(),
            t,
        )
        .unwrap();
        assert_eq!(r.expired, 1);
        assert!(r.errors.iter().any(|e| e.contains("has passed")));
    }

    #[test]
    fn missing_justification_component_and_review_are_rejected() {
        let t = parse_date("2026-12-19").unwrap();
        let r = validate_vex(&doc("", "2027-01-01"), &policy(), t).unwrap();
        assert!(
            r.errors.iter().any(|e| e.contains("justification")),
            "{:?}",
            r.errors
        );

        let bad = r#"{"@context":"https://openvex.dev/ns/v0.2.0","@id":"x","author":"a","timestamp":"t","statements":[
          {"vulnerability":{"name":"CVE-0000-1"},"products":[{"@id":"pkg:deb/debian/foo"}],"status":"not_affected","justification":"made_up"}]}"#;
        let r = validate_vex(bad, &policy(), t).unwrap();
        for want in [
            "version",
            "unknown justification",
            "reviewer_role",
            "evidence",
            "review_by",
        ] {
            assert!(
                r.errors.iter().any(|e| e.contains(want)),
                "{want}: {:?}",
                r.errors
            );
        }
    }

    #[test]
    fn review_window_is_bounded() {
        let t = parse_date("2026-12-19").unwrap();
        let r = validate_vex(
            &doc(r#","justification":"component_not_present""#, "2028-12-19"),
            &policy(),
            t,
        )
        .unwrap();
        assert!(r.errors.iter().any(|e| e.contains("more than 180 days")));
    }

    #[test]
    fn policy_mode_checked() {
        assert!(parse_policy("schema = 1\nmode = \"off\"\n").is_err());
        assert!(parse_policy("schema = 2\n").is_err());
        let p = policy();
        assert!(p.fail_on.kev && p.fail_on.expired_vex);
    }

    #[test]
    fn deny_ignores_need_review_dates() {
        let t = parse_date("2026-12-19").unwrap();
        let ok = "[advisories]\nignore = [\n  # reason\n  # review-by: 2027-03-19\n  { id = \"RUSTSEC-1\", reason = \"x\" },\n]\n";
        assert!(check_deny_ignores(ok, t).is_empty());
        let none = "[advisories]\nignore = [\n  # reason\n  \"RUSTSEC-2\",\n]\n";
        assert!(check_deny_ignores(none, t)[0].contains("no 'review-by"));
        let old = "[advisories]\nignore = [\n  # review-by: 2026-01-01\n  \"RUSTSEC-3\",\n]\n";
        assert!(check_deny_ignores(old, t)[0].contains("has passed"));
    }
}
