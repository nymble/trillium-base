// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! USB devices from sysfs (`/sys/bus/usb/devices`), with the ALSA cards, serial ports and
//! block devices behind each one. Read-only; works the same on a Pi 5 and a Pi Zero.

use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UsbDevice {
    /// Port path, stable for the same socket: "3-1", "1-1.2".
    pub port: String,
    /// "vvvv:pppp", lower case.
    pub usb_id: String,
    pub manufacturer: String,
    pub product: String,
    pub serial: String,
    pub bcd_device: String,
    /// ALSA card numbers.
    pub cards: Vec<u32>,
    /// Serial ports, e.g. "ttyACM0".
    pub ttys: Vec<String>,
    /// Whole-disk block devices, e.g. "sdb".
    pub disks: Vec<String>,
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// Walk interface directories (at most a few levels) for sound/cardN, tty/X and block/X.
fn children(dir: &Path, depth: u32, d: &mut UsbDevice) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let path = e.path();
        let is_dir = e
            .file_type()
            .map(|t| t.is_dir() && !t.is_symlink())
            .unwrap_or(false);
        match name.as_str() {
            "sound" => {
                for c in std::fs::read_dir(&path).into_iter().flatten().flatten() {
                    if let Some(n) = c
                        .file_name()
                        .to_string_lossy()
                        .strip_prefix("card")
                        .and_then(|n| n.parse().ok())
                    {
                        d.cards.push(n);
                    }
                }
            }
            "tty" => d.ttys.extend(
                std::fs::read_dir(&path)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|c| c.file_name().to_string_lossy().to_string()),
            ),
            "block" => d.disks.extend(
                std::fs::read_dir(&path)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|c| c.file_name().to_string_lossy().to_string()),
            ),
            _ if is_dir && depth > 0 && !name.starts_with("power") && !name.starts_with("ep_") => {
                children(&path, depth - 1, d)
            }
            _ => {}
        }
    }
}

/// Every USB device (not interfaces, not root hubs) under `root` (normally
/// `/sys/bus/usb/devices`).
pub fn list_in(root: &Path) -> Vec<UsbDevice> {
    let mut v = vec![];
    let Ok(rd) = std::fs::read_dir(root) else {
        return v;
    };
    for e in rd.flatten() {
        let port = e.file_name().to_string_lossy().to_string();
        if port.contains(':') || port.starts_with("usb") {
            continue;
        }
        let dir: PathBuf = e.path();
        let (vid, pid) = (read(&dir.join("idVendor")), read(&dir.join("idProduct")));
        if vid.is_empty() {
            continue;
        }
        let mut d = UsbDevice {
            port: port.clone(),
            usb_id: format!("{vid}:{pid}").to_lowercase(),
            manufacturer: read(&dir.join("manufacturer")),
            product: read(&dir.join("product")),
            serial: read(&dir.join("serial")),
            bcd_device: read(&dir.join("bcdDevice")),
            cards: vec![],
            ttys: vec![],
            disks: vec![],
        };
        for i in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let n = i.file_name().to_string_lossy().to_string();
            if n.starts_with(&format!("{port}:")) {
                children(&i.path(), 5, &mut d);
            }
        }
        d.cards.sort_unstable();
        d.ttys.sort();
        d.disks.sort();
        v.push(d);
    }
    v.sort_by(|a, b| a.port.cmp(&b.port));
    v
}

pub fn list() -> Vec<UsbDevice> {
    list_in(Path::new("/sys/bus/usb/devices"))
}

/// Serial number shown in the console: enough to tell two boards apart, not the whole id.
pub fn short_serial(s: &str) -> String {
    if s.len() <= 6 {
        s.to_string()
    } else {
        format!("…{}", &s[s.len() - 6..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(p: &Path, f: &str, s: &str) {
        std::fs::create_dir_all(p).unwrap();
        std::fs::write(p.join(f), s).unwrap();
    }

    #[test]
    fn finds_cards_ttys_and_disks() {
        let root = std::env::temp_dir().join(format!("tbase-fw-usb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let d = root.join("3-1");
        w(&d, "idVendor", "1209\n");
        w(&d, "idProduct", "0003\n");
        w(&d, "product", "Trillium\n");
        w(&d, "manufacturer", "M-of-N\n");
        std::fs::create_dir_all(d.join("3-1:1.2/sound/card4")).unwrap();
        std::fs::create_dir_all(d.join("3-1:1.0/tty/ttyACM0")).unwrap();
        let b = root.join("2-1");
        w(&b, "idVendor", "2886");
        w(&b, "idProduct", "0045");
        std::fs::create_dir_all(b.join("2-1:1.0/host1/target1:0:0/1:0:0:0/block/sdb")).unwrap();
        std::fs::create_dir_all(root.join("3-1:1.0")).unwrap();
        w(&root.join("usb3"), "idVendor", "1d6b");
        let v = list_in(&root);
        assert_eq!(v.len(), 2);
        assert_eq!(
            (v[0].port.as_str(), v[0].usb_id.as_str(), v[0].disks.clone()),
            ("2-1", "2886:0045", vec!["sdb".to_string()])
        );
        assert_eq!(
            (v[1].cards.clone(), v[1].ttys.clone(), v[1].product.as_str()),
            (vec![4], vec!["ttyACM0".to_string()], "Trillium")
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
