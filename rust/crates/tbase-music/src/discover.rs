// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Browse mDNS/DNS-SD for other Trillium Base library roots (`_tbase-library._tcp`)
//! and SMB hosts (`_smb._tcp`). Addresses are cached as hints only; a library is
//! identified by `library.yaml` `id`. Nothing is mounted or added automatically.

use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;

pub const LIBRARY_TYPE: &str = "_tbase-library._tcp";
pub const SMB_TYPE: &str = "_smb._tcp";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct Found {
    pub name: String,
    pub service: String,
    pub host: String,
    /// Last seen address (IPv4 or IPv6). A hint, never the identity.
    pub address: String,
    pub port: u16,
    #[serde(default)]
    pub txt: Vec<String>,
    /// From TXT `id=` when a Trillium Base library advertises its library.yaml id.
    #[serde(default)]
    pub library_id: String,
    #[serde(default)]
    pub role: String,
    /// Local folder path for a USB / media mount. Empty for network finds.
    #[serde(default)]
    pub path: String,
}

impl Found {
    pub fn from_txt_fill(mut self) -> Self {
        for t in &self.txt {
            if let Some(v) = t.strip_prefix("id=") {
                self.library_id = v.to_string();
            } else if let Some(v) = t.strip_prefix("role=") {
                self.role = v.to_string();
            }
        }
        self
    }
}

/// Parse `avahi-browse -t -r -p` output (semicolon-separated, resolved `=` lines).
pub fn parse_avahi_browse(text: &str) -> Vec<Found> {
    let mut out = vec![];
    for line in text.lines() {
        if !line.starts_with('=') {
            continue;
        }
        let c: Vec<&str> = line.split(';').collect();
        // =;iface;proto;name;type;domain;host;addr;port;txt...
        if c.len() < 9 {
            continue;
        }
        let txt = if c.len() > 9 {
            c[9..]
                .iter()
                .flat_map(|s| s.split_whitespace())
                .map(|s| s.trim_matches('"').to_string())
                .filter(|s| !s.is_empty())
                .collect()
        } else {
            vec![]
        };
        let port = c[8].parse().unwrap_or(0);
        out.push(
            Found {
                name: unescape_avahi(c[3]),
                service: c[4].to_string(),
                host: c[6].to_string(),
                address: c[7].to_string(),
                port,
                txt,
                ..Default::default()
            }
            .from_txt_fill(),
        );
    }
    out
}

fn unescape_avahi(s: &str) -> String {
    // Avahi escapes spaces as \032
    let mut out = String::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1].is_ascii_digit() {
            let n = std::str::from_utf8(&b[i + 1..i + 4])
                .ok()
                .and_then(|x| x.parse::<u8>().ok());
            if let Some(n) = n {
                out.push(n as char);
                i += 4;
                continue;
            }
        }
        out.push(b[i] as char);
        i += 1;
    }
    out
}

/// Run avahi-browse when the binary is present. Empty if avahi is not installed.
pub fn browse(service_type: &str) -> Result<Vec<Found>, String> {
    let out = match Command::new("avahi-browse")
        .args(["-t", "-r", "-p", service_type])
        .output()
    {
        Ok(o) => o,
        Err(_) => return Ok(vec![]),
    };
    if !out.status.success() && out.stdout.is_empty() {
        return Ok(vec![]);
    }
    Ok(parse_avahi_browse(&String::from_utf8_lossy(&out.stdout)))
}

pub fn browse_all() -> Result<Vec<Found>, String> {
    let mut v = browse(LIBRARY_TYPE)?;
    v.extend(browse(SMB_TYPE)?);
    // Dedup by (service, name, host).
    v.sort_by(|a, b| (&a.service, &a.name, &a.host).cmp(&(&b.service, &b.name, &b.host)));
    v.dedup_by(|a, b| a.service == b.service && a.name == b.name && a.host == b.host);
    Ok(v)
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct HintCache {
    pub found: Vec<Found>,
}

impl HintCache {
    pub fn load(path: &Path) -> HintCache {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn merge_and_save(&mut self, fresh: &[Found], path: &Path) -> Result<(), String> {
        for f in fresh {
            if let Some(old) = self.found.iter_mut().find(|x| {
                (!f.library_id.is_empty() && x.library_id == f.library_id)
                    || (x.service == f.service && x.name == f.name && x.host == f.host)
            }) {
                // Update hints only; identity stays library_id if we already had one.
                if old.library_id.is_empty() {
                    old.library_id = f.library_id.clone();
                }
                old.address = f.address.clone();
                old.host = f.host.clone();
                old.port = f.port;
                old.role = f.role.clone();
                old.txt = f.txt.clone();
            } else {
                self.found.push(f.clone());
            }
        }
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let t = serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into());
        std::fs::write(path, t).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// Removable / user media mounts (USB volumes). Paths only; nothing is added.
pub fn usb_mounts() -> Vec<Found> {
    let mut out = vec![];
    let text = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
    for line in text.lines() {
        let c: Vec<&str> = line.split_whitespace().collect();
        if c.len() < 2 {
            continue;
        }
        let dest = c[1];
        let ok = dest.starts_with("/media/")
            || dest.starts_with("/run/media/")
            || dest.starts_with("/mnt/") && !dest.starts_with("/mnt/net");
        if !ok {
            continue;
        }
        // Skip system-ish mounts.
        if dest == "/media" || dest.ends_with("/boot") || dest.ends_with("/efi") {
            continue;
        }
        let name = dest.rsplit('/').next().unwrap_or(dest).to_string();
        out.push(Found {
            name,
            service: "usb".into(),
            host: String::new(),
            address: String::new(),
            port: 0,
            txt: vec![],
            library_id: String::new(),
            role: String::new(),
            path: dest.to_string(),
        });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out.dedup_by(|a, b| a.path == b.path);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_resolved_browse_lines() {
        let text = "\
+;eth0;IPv4;Office\\032Base;_tbase-library._tcp;local\n\
=;eth0;IPv4;Office\\032Base;_tbase-library._tcp;local;office.local;192.168.1.20;8410;\"id=office-music\" \"role=branch\"\n\
=;eth0;IPv4;fileserver;_smb._tcp;local;fileserver.local;192.168.1.5;445;\n";
        let v = parse_avahi_browse(text);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].name, "Office Base");
        assert_eq!(v[0].library_id, "office-music");
        assert_eq!(v[0].role, "branch");
        assert_eq!(v[0].address, "192.168.1.20");
        assert_eq!(v[0].service, LIBRARY_TYPE);
        assert_eq!(v[1].service, SMB_TYPE);
        assert_eq!(v[1].host, "fileserver.local");
        assert!(v[1].library_id.is_empty());
    }

    #[test]
    fn hints_are_updated_without_changing_library_id() {
        let dir = std::env::temp_dir().join(format!("tbase-hint-{}", std::process::id()));
        let path = dir.join("discovered.json");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut c = HintCache::default();
        c.merge_and_save(
            &[Found {
                name: "x".into(),
                service: LIBRARY_TYPE.into(),
                host: "old.local".into(),
                address: "10.0.0.1".into(),
                library_id: "lib-a".into(),
                ..Default::default()
            }],
            &path,
        )
        .unwrap();
        let mut c = HintCache::load(&path);
        c.merge_and_save(
            &[Found {
                name: "x".into(),
                service: LIBRARY_TYPE.into(),
                host: "new.local".into(),
                address: "10.0.0.2".into(),
                library_id: "lib-a".into(),
                ..Default::default()
            }],
            &path,
        )
        .unwrap();
        let c = HintCache::load(&path);
        assert_eq!(c.found.len(), 1);
        assert_eq!(c.found[0].library_id, "lib-a");
        assert_eq!(c.found[0].address, "10.0.0.2");
        assert_eq!(c.found[0].host, "new.local");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
