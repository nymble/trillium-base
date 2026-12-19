// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Signed system releases (docs/system-updates.md): a whole-system image for an A/B slot.
//!
//! A system release is `system-manifest.json`, its minisign signature
//! `system-manifest.json.minisig`, and the image it names (`trillium-base-<version>.img.xz`,
//! the same file as the SD card image). The signature is checked with the update key built
//! in from `keys/update-signing.pub`, as for app updates, but the manifest has its own name
//! and schema, so a system manifest is never taken for an app update or the other way round.
//! Pure: callers read the files and hand over the bytes.

use serde::{Deserialize, Serialize};

pub const MANIFEST_NAME: &str = "system-manifest.json";
pub const SIG_NAME: &str = "system-manifest.json.minisig";
pub const SCHEMA: u32 = 1;
pub const PRODUCT: &str = "trillium-base-system";
pub const ARCH: &str = "aarch64-linux";
pub const BUILTIN_KEYS: &[&str] = &[include_str!("../../../../keys/update-signing.pub")];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SystemImage {
    /// File name next to the manifest: `trillium-base-<version>.img.xz`.
    pub name: String,
    /// SHA-256 of the compressed file.
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SystemManifest {
    pub schema: u32,
    pub product: String,
    pub version: String,
    /// "stable" or "beta".
    pub channel: String,
    #[serde(default)]
    pub commit: String,
    #[serde(default)]
    pub released: String,
    pub arch: String,
    #[serde(default)]
    pub notes: String,
    pub image: SystemImage,
}

/// Check the signature over `bytes` with any of `keys`, then parse and validate. Nothing in the
/// manifest is trusted before this returns Ok.
pub fn verify(bytes: &[u8], sig: &str, keys: &[&str]) -> Result<SystemManifest, String> {
    let sig = minisign_verify::Signature::decode(sig)
        .map_err(|e| format!("signature file unreadable: {e}"))?;
    let ok = keys.iter().any(|k| {
        minisign_verify::PublicKey::decode(k.trim())
            .or_else(|_| minisign_verify::PublicKey::from_base64(k.trim()))
            .is_ok_and(|pk| pk.verify(bytes, &sig, false).is_ok())
    });
    if !ok {
        return Err(
            "the system manifest's signature does not verify with the built-in update key".into(),
        );
    }
    let m: SystemManifest =
        serde_json::from_slice(bytes).map_err(|e| format!("system manifest: {e}"))?;
    validate(&m)?;
    Ok(m)
}

pub fn validate(m: &SystemManifest) -> Result<(), String> {
    if m.schema != SCHEMA {
        return Err(format!(
            "system manifest schema {} is not supported",
            m.schema
        ));
    }
    if m.product != PRODUCT {
        return Err(format!(
            "manifest is for {:?}, not a system release",
            m.product
        ));
    }
    if m.arch != ARCH {
        return Err(format!("manifest is for {}, this unit is {ARCH}", m.arch));
    }
    if !["stable", "beta"].contains(&m.channel.as_str()) {
        return Err(format!("unknown channel {:?}", m.channel));
    }
    semver::Version::parse(&m.version).map_err(|e| format!("version {:?}: {e}", m.version))?;
    let n = &m.image.name;
    let safe = n.ends_with(".img.xz")
        && !n.starts_with('.')
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b));
    if !safe {
        return Err(format!("unsafe image name {n:?}"));
    }
    if m.image.sha256.len() != 64
        || !m
            .image
            .sha256
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err("bad image sha256".into());
    }
    if m.image.size == 0 || m.image.size > 4 << 30 {
        return Err(format!("image size {} is out of range", m.image.size));
    }
    Ok(())
}

/// Newer than `running` (`/etc/trillium-release` VERSION_ID)? Equal or older is refused unless
/// the owner allows a downgrade.
pub fn is_newer(release: &str, running: &str) -> Result<bool, String> {
    let r = semver::Version::parse(release).map_err(|e| e.to_string())?;
    let c = semver::Version::parse(running.trim()).map_err(|e| format!("running version: {e}"))?;
    Ok(r > c)
}

/// VERSION_ID from `/etc/trillium-release`.
pub fn running_version(release_file: &str) -> Option<String> {
    release_file.lines().find_map(|l| {
        l.strip_prefix("VERSION_ID=")
            .map(|v| v.trim().trim_matches('"').to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m() -> SystemManifest {
        SystemManifest {
            schema: 1,
            product: PRODUCT.into(),
            version: "0.4.0-beta.6".into(),
            channel: "beta".into(),
            commit: String::new(),
            released: String::new(),
            arch: ARCH.into(),
            notes: String::new(),
            image: SystemImage {
                name: "trillium-base-0.4.0-beta.6.img.xz".into(),
                sha256: "a".repeat(64),
                size: 367_006_640,
            },
        }
    }

    #[test]
    fn validates_the_manifest() {
        assert!(validate(&m()).is_ok());
        let mut x = m();
        x.product = "trillium-base".into(); // an app manifest is not a system release
        assert!(validate(&x).is_err());
        for bad in ["../x.img.xz", "x.img", ".x.img.xz", "a b.img.xz"] {
            let mut x = m();
            x.image.name = bad.into();
            assert!(validate(&x).is_err(), "{bad}");
        }
        let mut x = m();
        x.image.sha256 = "A".repeat(64);
        assert!(validate(&x).is_err());
    }

    #[test]
    fn unsigned_manifests_are_refused() {
        let b = serde_json::to_vec(&m()).unwrap();
        assert!(verify(&b, "not a signature", BUILTIN_KEYS).is_err());
    }

    #[test]
    fn versions() {
        assert!(is_newer("0.4.0-beta.6", "0.4.0-beta.5").unwrap());
        assert!(!is_newer("0.4.0-beta.5", "0.4.0-beta.5").unwrap());
        assert!(is_newer("0.4.0", "0.4.0-beta.9").unwrap());
        assert_eq!(
            running_version("NAME=\"Trillium Base\"\nVERSION_ID=0.4.0-beta.6\n").as_deref(),
            Some("0.4.0-beta.6")
        );
    }
}
