// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Signed application updates (docs/updates.md).
//!
//! A release is a `manifest.json` plus `manifest.json.minisig` (minisign, Ed25519) and
//! the files it lists. The unit trusts only the public key built in from
//! `keys/update-signing.pub`. Flow: fetch and verify the manifest, refuse downgrades and
//! wrong channels, check the (not yet enforced) entitlement, download and check every
//! file's size and sha256 into a staging directory, swap each binary in with a rename
//! (keeping `<name>.prev`), restart the service, and roll back if the health check
//! fails. The I/O that touches the system (HTTP, systemctl, the health probe) goes
//! through [`Host`] so the logic is testable without a unit.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const MANIFEST_NAME: &str = "manifest.json";
pub const SIG_SUFFIX: &str = ".minisig";
pub const SCHEMA: u32 = 1;
pub const PRODUCT: &str = "trillium-base";
pub const ARCH: &str = "aarch64-linux";
pub const DEFAULT_SOURCE: &str = "github:nymble/trillium-base";
/// Binaries an update may replace in the install directory. Anything else is refused.
pub const INSTALLABLE: &[&str] = &["tbased", "tbasectl", "tbase-fw"];
/// The health check: the console answers 200 within this long after a restart.
pub const HEALTH_TIMEOUT: Duration = Duration::from_secs(10);
/// The public key(s) this build trusts. Rotation: ship a build that trusts old and new.
pub const BUILTIN_KEYS: &[&str] = &[include_str!("../../../../keys/update-signing.pub")];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: u32,
    pub product: String,
    pub version: String,
    /// "stable" or "beta".
    pub channel: String,
    #[serde(default)]
    pub commit: String,
    /// UTC, RFC 3339.
    #[serde(default)]
    pub released: String,
    /// Oldest image (`/etc/trillium-release` VERSION_ID) this release runs on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_image: Option<String>,
    pub arch: String,
    #[serde(default)]
    pub notes: String,
    /// Licensing hook. Parsed and passed to [`check_entitlement`], which does not enforce
    /// anything yet. Old units ignore unknown fields inside it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entitlement: Option<Entitlement>,
    pub files: Vec<FileEntry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileEntry {
    /// Asset name, next to the manifest (same release or directory).
    pub name: String,
    /// Name in the install directory (one of [`INSTALLABLE`]).
    pub install: String,
    pub sha256: String,
    pub size: u64,
}

/// Placeholder for paid or licensed releases: which product or tier the release belongs
/// to. `required` is recorded but not enforced in this version.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entitlement {
    #[serde(default)]
    pub product: String,
    #[serde(default)]
    pub tier: String,
    #[serde(default)]
    pub required: bool,
}

/// What the updater needs from the system.
pub trait Host {
    /// GET a URL; returns the body and the final URL after redirects.
    fn fetch(&self, url: &str) -> Result<(Vec<u8>, String), String>;
    /// Restart the console service.
    fn restart(&self) -> Result<(), String>;
    /// True once the console answers 200 within `timeout`.
    fn healthy(&self, timeout: Duration) -> bool;
    fn log(&self, line: &str);
}

/// Unit-side facts for one run.
pub struct Ctx {
    pub bin_dir: PathBuf,
    /// ~/.local/share/trillium-base/updates
    pub state_dir: PathBuf,
    pub current_version: String,
    pub channel: String,
    pub image_version: Option<String>,
    pub keys: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Installed {
    pub install: String,
    /// False when the file did not exist before (an image unit's first update): rolling
    /// back removes it so the image's copy in /usr/local/bin runs again.
    pub had_prev: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub version: String,
    pub channel: String,
    pub notes: String,
    pub released: String,
    pub manifest_url: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LastResult {
    pub action: String,
    pub ok: bool,
    pub message: String,
    pub at: String,
}

/// `state.json` in the state directory; read by the console's Updates card.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub installed_version: String,
    pub previous_version: String,
    pub installed: Vec<Installed>,
    pub last_check: String,
    pub available: Option<Offer>,
    pub last_result: Option<LastResult>,
}

impl State {
    pub fn load(dir: &Path) -> State {
        fs::read_to_string(dir.join("state.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let tmp = dir.join("state.json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self).unwrap_or_default())
            .map_err(|e| e.to_string())?;
        fs::rename(&tmp, dir.join("state.json")).map_err(|e| e.to_string())
    }
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    UpToDate(String),
    Installed { from: String, to: String },
    RolledBack { to: String },
}

// ------------------------------------------------------------------ verification

/// Verify `sig` (minisign text) over `bytes` with any trusted key, then parse and
/// validate the manifest. Nothing is trusted before this returns Ok.
pub fn verify_manifest(bytes: &[u8], sig: &str, keys: &[String]) -> Result<Manifest, String> {
    let sig = minisign_verify::Signature::decode(sig)
        .map_err(|e| format!("signature file unreadable: {e}"))?;
    let mut ok = false;
    for k in keys {
        let pk = minisign_verify::PublicKey::decode(k.trim())
            .or_else(|_| minisign_verify::PublicKey::from_base64(k.trim()));
        if let Ok(pk) = pk {
            if pk.verify(bytes, &sig, false).is_ok() {
                ok = true;
                break;
            }
        }
    }
    if !ok {
        return Err("manifest signature does not verify with the built-in update key".into());
    }
    let m: Manifest = serde_json::from_slice(bytes).map_err(|e| format!("manifest: {e}"))?;
    validate(&m)?;
    Ok(m)
}

pub fn validate(m: &Manifest) -> Result<(), String> {
    if m.schema != SCHEMA {
        return Err(format!(
            "manifest schema {} is not supported (this build reads {SCHEMA})",
            m.schema
        ));
    }
    if m.product != PRODUCT {
        return Err(format!("manifest is for {:?}, not {PRODUCT}", m.product));
    }
    if m.arch != ARCH {
        return Err(format!("manifest is for {}, this unit is {ARCH}", m.arch));
    }
    if !["stable", "beta"].contains(&m.channel.as_str()) {
        return Err(format!("unknown channel {:?}", m.channel));
    }
    parse_version(&m.version)?;
    if m.files.is_empty() {
        return Err("manifest lists no files".into());
    }
    for f in &m.files {
        let safe = !f.name.is_empty()
            && !f.name.contains('/')
            && !f.name.contains('\\')
            && !f.name.starts_with('.');
        if !safe {
            return Err(format!("unsafe file name {:?}", f.name));
        }
        if !INSTALLABLE.contains(&f.install.as_str()) {
            return Err(format!(
                "{:?} is not something an update may install",
                f.install
            ));
        }
        if f.sha256.len() != 64 || !f.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("{}: bad sha256", f.name));
        }
    }
    Ok(())
}

pub fn parse_version(v: &str) -> Result<semver::Version, String> {
    semver::Version::parse(v.trim().trim_start_matches('v'))
        .map_err(|e| format!("version {v:?}: {e}"))
}

pub fn cmp_versions(a: &str, b: &str) -> Result<Ordering, String> {
    Ok(parse_version(a)?.cmp(&parse_version(b)?))
}

/// Whether this unit should take the offered release. `Ok(true)`: newer (or an explicit
/// downgrade). `Ok(false)`: same version. Errors explain a refusal.
pub fn check_offer(m: &Manifest, ctx: &Ctx, allow_downgrade: bool) -> Result<bool, String> {
    if ctx.channel == "stable" && m.channel != "stable" {
        return Err(format!(
            "{} is a {} release; this unit follows stable",
            m.version, m.channel
        ));
    }
    if let (Some(min), Some(img)) = (&m.min_image, &ctx.image_version) {
        if cmp_versions(img, min)? == Ordering::Less {
            return Err(format!(
                "{} needs image {min} or later; this unit runs image {img}",
                m.version
            ));
        }
    }
    match cmp_versions(&m.version, &ctx.current_version)? {
        Ordering::Greater => Ok(true),
        Ordering::Equal => Ok(false),
        Ordering::Less if allow_downgrade => Ok(true),
        Ordering::Less => Err(format!(
            "downgrade refused: {} is older than the installed {} (use `trillium-base update rollback`)",
            m.version, ctx.current_version
        )),
    }
}

/// Licensing hook. Today every release is allowed; a release that says `required` is
/// noted in the log. Later this is where a unit's entitlement (a signed token from the
/// licence service) is checked against `product`/`tier`.
pub fn check_entitlement(m: &Manifest) -> Result<String, String> {
    Ok(match &m.entitlement {
        None => "no entitlement needed".into(),
        Some(e) if e.required => format!(
            "entitlement {}/{} requested; not enforced in this version",
            e.product, e.tier
        ),
        Some(e) => format!(
            "entitlement {}/{} (optional); not enforced",
            e.product, e.tier
        ),
    })
}

pub fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// The asset URL for `name` next to a manifest URL.
pub fn sibling_url(manifest_url: &str, name: &str) -> String {
    match manifest_url.rfind('/') {
        Some(i) => format!("{}/{}", &manifest_url[..i], name),
        None => name.to_string(),
    }
}

/// "HH:MM-HH:MM" (local time, may wrap past midnight); empty means any time.
pub fn in_window(window: &str, minute_of_day: u32) -> Result<bool, String> {
    let w = window.trim();
    if w.is_empty() {
        return Ok(true);
    }
    let parse = |s: &str| -> Result<u32, String> {
        let (h, m) = s
            .trim()
            .split_once(':')
            .ok_or_else(|| format!("bad time {s:?} (use HH:MM)"))?;
        let (h, m): (u32, u32) = (
            h.parse().map_err(|_| format!("bad hour in {s:?}"))?,
            m.parse().map_err(|_| format!("bad minute in {s:?}"))?,
        );
        if h > 23 || m > 59 {
            return Err(format!("bad time {s:?}"));
        }
        Ok(h * 60 + m)
    };
    let (a, b) = w
        .split_once('-')
        .ok_or_else(|| format!("bad window {w:?} (use HH:MM-HH:MM)"))?;
    let (a, b) = (parse(a)?, parse(b)?);
    Ok(if a <= b {
        (a..b).contains(&minute_of_day)
    } else {
        minute_of_day >= a || minute_of_day < b
    })
}

/// The manifest URL for a source: `github:owner/repo` or a direct http(s) URL.
/// Stable uses GitHub's "latest release" (never a pre-release); beta reads the release
/// list and takes the newest release, pre-release or not, that has a manifest.
pub fn manifest_url(source: &str, channel: &str, host: &dyn Host) -> Result<String, String> {
    let source = source.trim();
    if source.starts_with("https://") || source.starts_with("http://") {
        return Ok(source.to_string());
    }
    let repo = source
        .strip_prefix("github:")
        .ok_or_else(|| format!("unknown update source {source:?}"))?;
    if repo.split('/').count() != 2 {
        return Err(format!("bad GitHub repo {repo:?}"));
    }
    if channel == "stable" {
        return Ok(format!(
            "https://github.com/{repo}/releases/latest/download/{MANIFEST_NAME}"
        ));
    }
    let (body, _) = host.fetch(&format!(
        "https://api.github.com/repos/{repo}/releases?per_page=20"
    ))?;
    let list: serde_json::Value =
        serde_json::from_slice(&body).map_err(|e| format!("release list: {e}"))?;
    for r in list.as_array().into_iter().flatten() {
        if r["draft"].as_bool().unwrap_or(false) {
            continue;
        }
        for a in r["assets"].as_array().into_iter().flatten() {
            if a["name"] == MANIFEST_NAME {
                if let Some(u) = a["browser_download_url"].as_str() {
                    return Ok(u.to_string());
                }
            }
        }
    }
    Err(format!("no release with a {MANIFEST_NAME} on {repo} yet"))
}

/// Fetch and verify a manifest. Returns it with the final (post-redirect) URL, which is
/// the base for its files.
/// The signature and the release files are found next to the URL that was asked for, not
/// the URL a redirect ended at: GitHub release downloads redirect to one-off signed storage
/// URLs that have no siblings.
pub fn fetch_manifest(url: &str, ctx: &Ctx, host: &dyn Host) -> Result<(Manifest, String), String> {
    let (bytes, _) = host.fetch(url)?;
    let (sig, _) = host.fetch(&format!("{url}{SIG_SUFFIX}"))?;
    let sig = String::from_utf8(sig).map_err(|_| "signature is not text".to_string())?;
    Ok((verify_manifest(&bytes, &sig, &ctx.keys)?, url.to_string()))
}

/// Download every file into `<state_dir>/staged/<version>/`, checking size and sha256.
pub fn stage(m: &Manifest, base_url: &str, ctx: &Ctx, host: &dyn Host) -> Result<PathBuf, String> {
    let dir = ctx.state_dir.join("staged").join(&m.version);
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for f in &m.files {
        let p = dir.join(&f.name);
        if let Ok(b) = fs::read(&p) {
            if b.len() as u64 == f.size && sha256_hex(&b) == f.sha256.to_lowercase() {
                continue;
            }
        }
        let (b, _) = host.fetch(&sibling_url(base_url, &f.name))?;
        if b.len() as u64 != f.size {
            return Err(format!(
                "{}: size {} does not match the manifest ({})",
                f.name,
                b.len(),
                f.size
            ));
        }
        let h = sha256_hex(&b);
        if h != f.sha256.to_lowercase() {
            return Err(format!(
                "{}: sha256 {h} does not match the manifest",
                f.name
            ));
        }
        fs::write(&p, &b).map_err(|e| format!("{}: {e}", p.display()))?;
        host.log(&format!("staged {} ({} bytes, sha256 ok)", f.name, f.size));
    }
    Ok(dir)
}

fn set_exec(p: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(p, fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("{}: {e}", p.display()))?;
    }
    Ok(())
}

/// Copy `src` next to `dst` and rename it over `dst`: one atomic step, and no "Text
/// file busy" for a running binary.
fn place(src: &Path, dst: &Path) -> Result<(), String> {
    let tmp = dst.with_extension("update-tmp");
    fs::copy(src, &tmp).map_err(|e| format!("{} -> {}: {e}", src.display(), tmp.display()))?;
    set_exec(&tmp)?;
    fs::rename(&tmp, dst).map_err(|e| format!("{}: {e}", dst.display()))
}

fn prev_of(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".prev");
    PathBuf::from(s)
}

/// Swap the staged files in, keeping each current one as `<name>.prev`. tbased goes last.
pub fn install(m: &Manifest, staged: &Path, ctx: &Ctx) -> Result<Vec<Installed>, String> {
    let mut files: Vec<&FileEntry> = m.files.iter().collect();
    files.sort_by_key(|f| f.install == "tbased");
    let mut done = Vec::new();
    for f in files {
        let dst = ctx.bin_dir.join(&f.install);
        let had_prev = dst.exists();
        if had_prev {
            place(&dst, &prev_of(&dst))?;
        }
        place(&staged.join(&f.name), &dst)?;
        done.push(Installed {
            install: f.install.clone(),
            had_prev,
        });
    }
    Ok(done)
}

/// Put the `.prev` files back (or remove files that were new).
pub fn restore(installed: &[Installed], ctx: &Ctx) -> Result<(), String> {
    for i in installed {
        let dst = ctx.bin_dir.join(&i.install);
        if i.had_prev {
            let prev = prev_of(&dst);
            if !prev.exists() {
                return Err(format!(
                    "{} is missing; cannot roll back {}",
                    prev.display(),
                    i.install
                ));
            }
            place(&prev, &dst)?;
        } else {
            let _ = fs::remove_file(&dst);
        }
    }
    Ok(())
}

fn finish(ctx: &Ctx, st: &mut State, action: &str, r: &Result<Outcome, String>, now: &str) {
    let (ok, message) = match r {
        Ok(Outcome::UpToDate(v)) => (true, format!("up to date ({v})")),
        Ok(Outcome::Installed { from, to }) => (true, format!("updated {from} -> {to}")),
        Ok(Outcome::RolledBack { to }) => (true, format!("rolled back to {to}")),
        Err(e) => (false, e.clone()),
    };
    st.last_result = Some(LastResult {
        action: action.into(),
        ok,
        message,
        at: now.into(),
    });
    let _ = st.save(&ctx.state_dir);
}

/// Check only: fetch and verify, record what is available.
pub fn check(ctx: &Ctx, source: &str, host: &dyn Host, now: &str) -> Result<Option<Offer>, String> {
    let mut st = State::load(&ctx.state_dir);
    let r = (|| {
        let url = manifest_url(source, &ctx.channel, host)?;
        let (m, final_url) = fetch_manifest(&url, ctx, host)?;
        let newer = check_offer(&m, ctx, false).unwrap_or(false);
        Ok::<_, String>(newer.then_some(Offer {
            version: m.version,
            channel: m.channel,
            notes: m.notes,
            released: m.released,
            manifest_url: final_url,
        }))
    })();
    st.last_check = now.into();
    match &r {
        Ok(o) => {
            st.available = o.clone();
            let msg = o
                .as_ref()
                .map(|o| format!("{} available", o.version))
                .unwrap_or_else(|| format!("up to date ({})", ctx.current_version));
            host.log(&format!("check: {msg}"));
            st.last_result = Some(LastResult {
                action: "check".into(),
                ok: true,
                message: msg,
                at: now.into(),
            });
        }
        Err(e) => {
            host.log(&format!("check failed: {e}"));
            st.last_result = Some(LastResult {
                action: "check".into(),
                ok: false,
                message: e.clone(),
                at: now.into(),
            });
        }
    }
    let _ = st.save(&ctx.state_dir);
    r
}

/// Fetch, verify, stage, swap, restart, health-check; roll back on a failed check.
pub fn apply(
    ctx: &Ctx,
    source: &str,
    host: &dyn Host,
    allow_downgrade: bool,
    now: &str,
) -> Result<Outcome, String> {
    let mut st = State::load(&ctx.state_dir);
    let r = apply_inner(ctx, source, host, allow_downgrade, &mut st);
    match &r {
        Ok(o) => host.log(&format!("apply: {o:?}")),
        Err(e) => host.log(&format!("apply failed: {e}")),
    }
    finish(ctx, &mut st, "apply", &r, now);
    r
}

fn apply_inner(
    ctx: &Ctx,
    source: &str,
    host: &dyn Host,
    allow_downgrade: bool,
    st: &mut State,
) -> Result<Outcome, String> {
    let url = manifest_url(source, &ctx.channel, host)?;
    let (m, final_url) = fetch_manifest(&url, ctx, host)?;
    host.log(&format!(
        "manifest {} ({}) verified from {final_url}",
        m.version, m.channel
    ));
    if !check_offer(&m, ctx, allow_downgrade)? {
        st.available = None;
        return Ok(Outcome::UpToDate(m.version));
    }
    host.log(&check_entitlement(&m)?);
    let staged = stage(&m, &final_url, ctx, host)?;
    let installed = install(&m, &staged, ctx).map_err(|e| format!("install: {e}"))?;
    host.log(&format!(
        "installed {} file(s); restarting tbased",
        installed.len()
    ));
    let restarted = host.restart();
    if restarted.is_ok() && host.healthy(HEALTH_TIMEOUT) {
        st.previous_version = ctx.current_version.clone();
        st.installed_version = m.version.clone();
        st.installed = installed;
        st.available = None;
        let _ = fs::remove_dir_all(&staged);
        return Ok(Outcome::Installed {
            from: ctx.current_version.clone(),
            to: m.version,
        });
    }
    let why = restarted.err().unwrap_or_else(|| {
        format!(
            "console did not answer 200 within {} s",
            HEALTH_TIMEOUT.as_secs()
        )
    });
    host.log(&format!("health check failed ({why}); rolling back"));
    restore(&installed, ctx)?;
    host.restart()?;
    let back = if host.healthy(HEALTH_TIMEOUT) {
        "previous build is running"
    } else {
        "previous build restored but not answering yet"
    };
    Err(format!(
        "{} failed its health check ({why}); rolled back, {back}",
        m.version
    ))
}

/// Explicit rollback to the `.prev` builds of the last update (or of a manual deploy).
pub fn rollback(ctx: &Ctx, host: &dyn Host, now: &str) -> Result<Outcome, String> {
    let mut st = State::load(&ctx.state_dir);
    let r = (|| {
        let installed: Vec<Installed> = if st.installed.is_empty() {
            INSTALLABLE
                .iter()
                .filter(|n| prev_of(&ctx.bin_dir.join(n)).exists())
                .map(|n| Installed {
                    install: n.to_string(),
                    had_prev: true,
                })
                .collect()
        } else {
            st.installed.clone()
        };
        if installed.is_empty() {
            return Err("nothing to roll back to (no .prev builds)".to_string());
        }
        restore(&installed, ctx)?;
        host.restart()?;
        if !host.healthy(HEALTH_TIMEOUT) {
            return Err(format!(
                "rolled back, but the console did not answer 200 within {} s",
                HEALTH_TIMEOUT.as_secs()
            ));
        }
        let to = if st.previous_version.is_empty() {
            "the previous build".to_string()
        } else {
            st.previous_version.clone()
        };
        st.installed_version = st.previous_version.clone();
        st.previous_version.clear();
        st.installed.clear();
        Ok(Outcome::RolledBack { to })
    })();
    match &r {
        Ok(o) => host.log(&format!("rollback: {o:?}")),
        Err(e) => host.log(&format!("rollback failed: {e}")),
    }
    finish(ctx, &mut st, "rollback", &r, now);
    r
}

#[cfg(test)]
mod tests;
