// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! The report as plain text, for `trillium-base system drives`.

use std::fmt::Write;

use crate::{Medium, SystemReport, VerdictState};

fn size(bytes: u64) -> String {
    const G: f64 = 1024.0 * 1024.0 * 1024.0;
    let g = bytes as f64 / G;
    if g >= 1000.0 {
        format!("{:.1} TiB", g / 1024.0)
    } else if g >= 10.0 {
        format!("{g:.0} GiB")
    } else {
        format!("{g:.1} GiB")
    }
}

pub fn medium_word(m: Medium) -> &'static str {
    match m {
        Medium::Sd => "SD card",
        Medium::Nvme => "NVMe drive",
        Medium::Usb => "USB drive",
        Medium::Other => "disk",
    }
}

pub fn verdict_word(v: VerdictState) -> &'static str {
    match v {
        VerdictState::Ready => "ready to install",
        VerdictState::SlowLink => "works, slow link",
        VerdictState::HealthWarning => "health warning",
        VerdictState::NotUsable => "not usable",
        VerdictState::System => "running system",
        VerdictState::NotApplicable => "",
    }
}

pub fn summary(r: &SystemReport) -> String {
    let mut s = String::new();
    let started = match (&r.boot.disk, r.boot.medium) {
        (Some(d), Some(m)) => format!("{} ({d})", medium_word(m)),
        _ => "unknown".into(),
    };
    let _ = write!(s, "Started from:  {started}");
    if let Some(p) = r.boot.partition {
        let _ = write!(s, ", boot partition {p}");
    }
    if r.boot.tryboot == Some(true) {
        s.push_str(", trial boot (tryboot)");
    }
    s.push('\n');
    let bl = &r.bootloader;
    let _ = writeln!(
        s,
        "Bootloader:    {}; start-up order {} ({}); PCIE_PROBE {}",
        bl.version.as_deref().unwrap_or("version unknown"),
        bl.boot_order.as_deref().unwrap_or("unknown"),
        if bl.boot_order_sources.is_empty() {
            "?".to_string()
        } else {
            bl.boot_order_sources.join(", ")
        },
        match bl.pcie_probe {
            Some(true) => "on",
            Some(false) => "off",
            None => "not set",
        }
    );
    for d in &r.drives {
        let _ = write!(
            s,
            "\n{} {}  {}  {}",
            medium_word(d.medium),
            d.name,
            size(d.size_bytes),
            if d.model.is_empty() { "-" } else { &d.model }
        );
        let w = verdict_word(d.verdict.state);
        if !w.is_empty() {
            let _ = write!(s, "  [{w}]");
        }
        s.push('\n');
        let _ = writeln!(s, "  id:          {}", d.id);
        if let Some(l) = &d.link {
            let _ = writeln!(s, "  PCIe link:   {} GT/s x{}", l.speed_gts, l.width);
        }
        if let Some(h) = &d.health {
            let mut parts = Vec::new();
            if let Some(p) = h.passed {
                parts.push(if p {
                    "passed".to_string()
                } else {
                    "FAILING".to_string()
                });
            }
            if let Some(t) = h.temperature_c {
                parts.push(format!("{t} °C"));
            }
            if let Some(u) = h.percentage_used {
                parts.push(format!("{u}% life used"));
            }
            if let Some(b) = h.written_bytes {
                parts.push(format!("{} written", size(b)));
            }
            parts.push(format!("{} media errors", h.media_errors));
            let _ = writeln!(s, "  health:      {}", parts.join(", "));
        }
        if d.partitions.is_empty() {
            let _ = writeln!(s, "  partitions:  none");
        }
        for p in &d.partitions {
            let _ = writeln!(
                s,
                "  {:<12} {:>9}  {:<5} {}{}",
                p.name,
                size(p.size_bytes),
                p.fstype.as_deref().unwrap_or("-"),
                p.label.as_deref().unwrap_or(""),
                if p.mounts.is_empty() {
                    String::new()
                } else {
                    format!("  on {}", p.mounts.join(", "))
                }
            );
        }
        for why in &d.verdict.reasons {
            let _ = writeln!(s, "  - {why}");
        }
    }
    if !r.setup_needs.is_empty() {
        s.push_str("\nAn NVMe install would also:\n");
        for n in &r.setup_needs {
            let _ = writeln!(s, "  - {n}");
        }
    }
    s
}
