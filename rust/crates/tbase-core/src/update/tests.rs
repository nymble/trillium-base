// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Updater tests against a fixture release signed with a throwaway test key
//! (fixtures/test-key.pub; its secret half was discarded, not the update key).

use super::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

const MANIFEST: &[u8] = include_bytes!("fixtures/manifest.json");
const SIG: &str = include_str!("fixtures/manifest.json.minisig");
const TEST_KEY: &str = include_str!("fixtures/test-key.pub");
const URL: &str = "https://example.test/rel/manifest.json";

struct Fake {
    files: HashMap<String, Vec<u8>>,
    healthy: Cell<Vec<bool>>,
    restarts: Cell<u32>,
    log: RefCell<Vec<String>>,
    /// Answer like GitHub: every download ends at a one-off signed storage URL.
    redirect: bool,
}

impl Fake {
    fn new(health: Vec<bool>) -> Fake {
        let mut files = HashMap::new();
        files.insert(URL.to_string(), MANIFEST.to_vec());
        files.insert(format!("{URL}.minisig"), SIG.as_bytes().to_vec());
        files.insert(
            "https://example.test/rel/tbased".into(),
            b"tbased-new\n".to_vec(),
        );
        files.insert(
            "https://example.test/rel/tbasectl".into(),
            b"tbasectl-new\n".to_vec(),
        );
        Fake {
            files,
            healthy: Cell::new(health),
            restarts: Cell::new(0),
            log: RefCell::new(vec![]),
            redirect: false,
        }
    }
}

impl Host for Fake {
    fn fetch(&self, url: &str) -> Result<(Vec<u8>, String), String> {
        let fin = if self.redirect {
            format!("https://storage.example.test/obj?sig={}&exp=1", url.len())
        } else {
            url.to_string()
        };
        self.files
            .get(url)
            .cloned()
            .map(|b| (b, fin))
            .ok_or_else(|| format!("404 {url}"))
    }
    fn restart(&self) -> Result<(), String> {
        self.restarts.set(self.restarts.get() + 1);
        Ok(())
    }
    fn healthy(&self, _t: Duration) -> bool {
        let mut v = self.healthy.take();
        let r = if v.is_empty() { true } else { v.remove(0) };
        self.healthy.set(v);
        r
    }
    fn log(&self, line: &str) {
        self.log.borrow_mut().push(line.to_string());
    }
}

fn ctx(current: &str, channel: &str) -> (Ctx, PathBuf) {
    let n = format!("tbase-update-test-{}-{}", std::process::id(), rand_suffix());
    let root = std::env::temp_dir().join(n);
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("tbased"), b"tbased-old\n").unwrap();
    fs::write(bin.join("tbasectl"), b"tbasectl-old\n").unwrap();
    let c = Ctx {
        bin_dir: bin,
        state_dir: root.join("updates"),
        current_version: current.into(),
        channel: channel.into(),
        image_version: None,
        keys: vec![TEST_KEY.to_string()],
    };
    (c, root)
}

fn rand_suffix() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed)
}

fn read(c: &Ctx, n: &str) -> String {
    fs::read_to_string(c.bin_dir.join(n)).unwrap()
}

#[test]
fn redirected_downloads_still_find_signature_and_files() {
    let (c, _r) = ctx("0.1.0", "beta");
    let mut f = Fake::new(vec![]);
    f.redirect = true;
    let (m, base) = fetch_manifest(URL, &c, &f).unwrap();
    assert_eq!(m.version, "9.9.9-test.1");
    assert_eq!(base, URL);
    assert!(apply(&c, URL, &f, false, "t").is_ok());
    assert_eq!(read(&c, "tbased"), "tbased-new\n");
}

#[test]
fn good_signature_verifies() {
    let m = verify_manifest(MANIFEST, SIG, &[TEST_KEY.to_string()]).unwrap();
    assert_eq!(m.version, "9.9.9-test.1");
}

#[test]
fn signature_failure_tampered_manifest() {
    let mut bad = MANIFEST.to_vec();
    let i = bad.windows(4).position(|w| w == b"test").unwrap();
    bad[i] = b'T';
    let e = verify_manifest(&bad, SIG, &[TEST_KEY.to_string()]).unwrap_err();
    assert!(e.contains("signature"), "{e}");
}

#[test]
fn signature_failure_wrong_key() {
    // The built-in (development) key did not sign the fixture.
    let keys: Vec<String> = BUILTIN_KEYS.iter().map(|s| s.to_string()).collect();
    assert!(verify_manifest(MANIFEST, SIG, &keys).is_err());
}

#[test]
fn signature_failure_blocks_apply() {
    let (c, _r) = ctx("0.1.0", "beta");
    let mut f = Fake::new(vec![]);
    f.files.insert(
        format!("{URL}.minisig"),
        b"untrusted comment: x\nnot a signature\n".to_vec(),
    );
    assert!(apply(&c, URL, &f, false, "t").is_err());
    assert_eq!(read(&c, "tbased"), "tbased-old\n");
    assert_eq!(f.restarts.get(), 0);
}

#[test]
fn bad_hash_is_refused_and_nothing_installed() {
    let (c, _r) = ctx("0.1.0", "beta");
    let mut f = Fake::new(vec![]);
    f.files.insert(
        "https://example.test/rel/tbased".into(),
        b"tbased-evil\n"[..11].to_vec(),
    );
    let e = apply(&c, URL, &f, false, "t").unwrap_err();
    assert!(e.contains("sha256"), "{e}");
    assert_eq!(read(&c, "tbased"), "tbased-old\n");
    assert_eq!(f.restarts.get(), 0);
}

#[test]
fn wrong_size_is_refused() {
    let (c, _r) = ctx("0.1.0", "beta");
    let mut f = Fake::new(vec![]);
    f.files.insert(
        "https://example.test/rel/tbasectl".into(),
        b"short".to_vec(),
    );
    assert!(apply(&c, URL, &f, false, "t").unwrap_err().contains("size"));
}

#[test]
fn downgrade_is_refused_unless_explicit() {
    let (c, _r) = ctx("10.0.0", "beta");
    let f = Fake::new(vec![]);
    let e = apply(&c, URL, &f, false, "t").unwrap_err();
    assert!(e.contains("downgrade refused"), "{e}");
    assert_eq!(read(&c, "tbased"), "tbased-old\n");
    let m = verify_manifest(MANIFEST, SIG, &c.keys).unwrap();
    assert!(check_offer(&m, &c, true).unwrap());
}

#[test]
fn same_version_is_up_to_date() {
    let (c, _r) = ctx("9.9.9-test.1", "beta");
    let f = Fake::new(vec![]);
    assert_eq!(
        apply(&c, URL, &f, false, "t").unwrap(),
        Outcome::UpToDate("9.9.9-test.1".into())
    );
    assert_eq!(f.restarts.get(), 0);
}

#[test]
fn stable_unit_refuses_beta_release() {
    let (c, _r) = ctx("0.1.0", "stable");
    assert!(apply(&c, URL, &Fake::new(vec![]), false, "t")
        .unwrap_err()
        .contains("follows stable"));
}

#[test]
fn image_too_old_is_refused() {
    let (mut c, _r) = ctx("0.1.0", "beta");
    c.image_version = Some("0.2.0".into());
    assert!(apply(&c, URL, &Fake::new(vec![]), false, "t")
        .unwrap_err()
        .contains("needs image"));
}

#[test]
fn apply_swaps_and_keeps_prev() {
    let (c, _r) = ctx("0.1.0", "beta");
    let f = Fake::new(vec![true]);
    let o = apply(&c, URL, &f, false, "t").unwrap();
    assert_eq!(
        o,
        Outcome::Installed {
            from: "0.1.0".into(),
            to: "9.9.9-test.1".into()
        }
    );
    assert_eq!(read(&c, "tbased"), "tbased-new\n");
    assert_eq!(read(&c, "tbased.prev"), "tbased-old\n");
    assert_eq!(read(&c, "tbasectl.prev"), "tbasectl-old\n");
    let st = State::load(&c.state_dir);
    assert_eq!(st.installed_version, "9.9.9-test.1");
    assert_eq!(st.previous_version, "0.1.0");
    assert!(st.last_result.unwrap().ok);
}

#[test]
fn failed_health_check_rolls_back() {
    let (c, _r) = ctx("0.1.0", "beta");
    let f = Fake::new(vec![false, true]);
    let e = apply(&c, URL, &f, false, "t").unwrap_err();
    assert!(e.contains("rolled back"), "{e}");
    assert_eq!(read(&c, "tbased"), "tbased-old\n");
    assert_eq!(read(&c, "tbasectl"), "tbasectl-old\n");
    assert_eq!(f.restarts.get(), 2);
    assert!(!State::load(&c.state_dir).last_result.unwrap().ok);
}

#[test]
fn explicit_rollback_restores_prev() {
    let (c, _r) = ctx("0.1.0", "beta");
    let f = Fake::new(vec![]);
    apply(&c, URL, &f, false, "t").unwrap();
    assert_eq!(
        rollback(&c, &f, "t").unwrap(),
        Outcome::RolledBack { to: "0.1.0".into() }
    );
    assert_eq!(read(&c, "tbased"), "tbased-old\n");
    assert_eq!(read(&c, "tbasectl"), "tbasectl-old\n");
}

#[test]
fn rollback_removes_files_that_were_new() {
    let (c, _r) = ctx("0.1.0", "beta");
    fs::remove_file(c.bin_dir.join("tbasectl")).unwrap();
    let f = Fake::new(vec![]);
    apply(&c, URL, &f, false, "t").unwrap();
    rollback(&c, &f, "t").unwrap();
    assert!(!c.bin_dir.join("tbasectl").exists());
}

#[test]
fn entitlement_is_a_noop() {
    let m = verify_manifest(MANIFEST, SIG, &[TEST_KEY.to_string()]).unwrap();
    assert!(m.entitlement.as_ref().unwrap().required);
    assert!(check_entitlement(&m).unwrap().contains("not enforced"));
    let mut m2 = m.clone();
    m2.entitlement = None;
    assert!(check_entitlement(&m2).is_ok());
    // and apply goes through with a required entitlement present
    let (c, _r) = ctx("0.1.0", "beta");
    assert!(apply(&c, URL, &Fake::new(vec![]), false, "t").is_ok());
}

#[test]
fn check_records_offer() {
    let (c, _r) = ctx("0.1.0", "beta");
    let o = check(&c, URL, &Fake::new(vec![]), "t").unwrap().unwrap();
    assert_eq!(o.version, "9.9.9-test.1");
    assert_eq!(
        State::load(&c.state_dir).available.unwrap().version,
        "9.9.9-test.1"
    );
}

#[test]
fn validation_rejects_unsafe_names_and_targets() {
    let mut m = verify_manifest(MANIFEST, SIG, &[TEST_KEY.to_string()]).unwrap();
    m.files[0].name = "../x".into();
    assert!(validate(&m).is_err());
    m.files[0].name = "tbased".into();
    m.files[0].install = "bash".into();
    assert!(validate(&m).is_err());
}

#[test]
fn windows_and_versions() {
    assert!(in_window("", 0).unwrap());
    assert!(in_window("03:00-05:00", 3 * 60).unwrap());
    assert!(!in_window("03:00-05:00", 5 * 60).unwrap());
    assert!(in_window("23:00-01:00", 30).unwrap());
    assert!(in_window("nope", 0).is_err());
    assert_eq!(
        cmp_versions("0.4.0-beta.2", "0.4.0-beta.1").unwrap(),
        Ordering::Greater
    );
    assert_eq!(
        cmp_versions("0.4.0", "0.4.0-beta.9").unwrap(),
        Ordering::Greater
    );
    assert_eq!(
        sibling_url("https://h/a/b/manifest.json", "tbased"),
        "https://h/a/b/tbased"
    );
}
