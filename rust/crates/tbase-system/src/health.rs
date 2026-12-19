// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! NVMe health from `smartctl --json` (the NVMe SMART / Health Information log).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Host, Program};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Health {
    /// smartctl's overall assessment; None when it did not give one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passed: Option<bool>,
    /// NVMe critical warning bits (0 = none). See [Health::warnings].
    pub critical_warning: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature_c: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_spare_pct: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spare_threshold_pct: Option<u64>,
    /// Vendor estimate of life used; may exceed 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percentage_used: Option<u64>,
    pub media_errors: u64,
    pub error_log_entries: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_on_hours: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsafe_shutdowns: Option<u64>,
    /// Host writes, from data units written (1 unit = 512 000 bytes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firmware: Option<String>,
}

impl Health {
    /// The critical warning bits in words (NVMe base specification, SMART log byte 0).
    pub fn warnings(&self) -> Vec<&'static str> {
        let w = self.critical_warning;
        let mut v = Vec::new();
        if w & 0x01 != 0 {
            v.push("spare capacity below the threshold");
        }
        if w & 0x02 != 0 {
            v.push("temperature outside the safe range");
        }
        if w & 0x04 != 0 {
            v.push("reliability degraded by media errors");
        }
        if w & 0x08 != 0 {
            v.push("the drive has switched itself to read-only");
        }
        if w & 0x10 != 0 {
            v.push("volatile memory backup failed");
        }
        v
    }
}

/// Parse `smartctl --json=c -a /dev/nvmeXnY`. None when there is no NVMe health log.
pub fn parse_smartctl(json: &str) -> Option<Health> {
    let v: Value = serde_json::from_str(json).ok()?;
    let log = v.get("nvme_smart_health_information_log")?;
    let u = |k: &str| log.get(k).and_then(Value::as_u64);
    Some(Health {
        passed: v
            .get("smart_status")
            .and_then(|s| s.get("passed"))
            .and_then(Value::as_bool),
        critical_warning: u("critical_warning").unwrap_or(0).min(255) as u8,
        temperature_c: log.get("temperature").and_then(Value::as_i64).or_else(|| {
            v.get("temperature")
                .and_then(|t| t.get("current"))
                .and_then(Value::as_i64)
        }),
        available_spare_pct: u("available_spare"),
        spare_threshold_pct: u("available_spare_threshold"),
        percentage_used: u("percentage_used"),
        media_errors: u("media_errors").unwrap_or(0),
        error_log_entries: u("num_err_log_entries").unwrap_or(0),
        power_on_hours: u("power_on_hours"),
        unsafe_shutdowns: u("unsafe_shutdowns"),
        written_bytes: u("data_units_written").map(|n| n.saturating_mul(512_000)),
        firmware: v
            .get("firmware_version")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

/// Valid kernel name of an NVMe namespace: nvme<digits>n<digits>.
pub fn valid_nvme_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("nvme") else {
        return false;
    };
    let Some((c, n)) = rest.split_once('n') else {
        return false;
    };
    let digits = |s: &str| (1..=3).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    digits(c) && digits(n)
}

/// Read the health log of one NVMe disk (by kernel name, checked again here).
pub fn smart(host: &dyn Host, name: &str) -> Option<Health> {
    if !valid_nvme_name(name) {
        return None;
    }
    let dev = format!("/dev/{name}");
    let out = host.run(Program::Smartctl, &["--json=c", "-a", &dev])?;
    parse_smartctl(&out)
}
