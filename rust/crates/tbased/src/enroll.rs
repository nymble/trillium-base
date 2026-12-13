// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Console enrollment: one-time pairing codes that a new browser exchanges for the console
//! token. One module, shared by the daemon (HTTP API, Settings page) and the command line
//! (`trillium-base pair --qr | --status | --cancel`, the HDMI boot QR), so every entry
//! point follows the same state machine. See docs/enrollment.md.
//!
//! States (persisted in one 0600 file, so the CLI and the daemon agree, and a restart
//! neither resets the attempt budget nor revives a used code):
//!
//! ```text
//!   Idle ──issue──▶ Pending{code, expires, fails}
//!   Pending ──issue(Reuse, ≥60 s left)──▶ Pending (same code, same expiry)
//!   Pending ──issue(Rotate) / issue(Reuse, <60 s left)──▶ Pending (new code, fails = 0)
//!   Pending ──redeem(right code)──▶ Idle   (file removed before the token is released)
//!   Pending ──redeem(wrong)──▶ Pending{fails+1} ──fails = MAX_FAILS_PER_CODE──▶ Idle (burned)
//!   Pending ──now > expires──▶ Idle (expired; removed on next touch)
//!   Pending ──cancel──▶ Idle
//!   any corrupt / unreadable file ──▶ Idle (file removed)
//! ```
//!
//! Each source address also has its own budget (MAX_FAILS_PER_SOURCE wrong codes, then
//! locked out for SOURCE_LOCKOUT_SECS), kept in memory, so one noisy client cannot burn a
//! code for everybody (S13) while the per-code limit stays as the backstop.
//!
//! Every operation is short, synchronous file work (no fsync: the code lives 5 minutes)
//! under an exclusive flock on a sibling lock file, taken with a bounded wait. The daemon
//! calls it from spawn_blocking with a timeout, never on an async worker.

#![allow(dead_code)] // the CLI uses a subset of the API

use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::net::IpAddr;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Lifetime of a code.
pub const TTL_SECS: u64 = 300;
/// "Show a pairing code" again returns the active code while it has at least this long left.
pub const REUSE_MIN_SECS: u64 = 60;
/// Code length (characters from ALPHABET), shown as XXXX-XXXX.
pub const CODE_LEN: usize = 8;
/// No 0/O, 1/I/L: 31 symbols, 8 characters, about 8.5e11 codes.
pub const ALPHABET: &[u8] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";
/// Wrong codes from one address before that address is locked out.
pub const MAX_FAILS_PER_SOURCE: u32 = 5;
/// How long a source stays locked out.
pub const SOURCE_LOCKOUT_SECS: u64 = 600;
/// Wrong codes in total before the code is destroyed (backstop).
pub const MAX_FAILS_PER_CODE: u32 = 20;
/// Longest input considered at all.
pub const MAX_INPUT: usize = 64;
/// Sources remembered at once (oldest dropped first).
const MAX_SOURCES: usize = 256;
/// Longest wait for the lock file before an operation gives up with WouldBlock.
const LOCK_WAIT: Duration = Duration::from_secs(2);

// ------------------------------------------------------------------ secrets

/// Bytes that are overwritten when dropped. Never Debug-printed.
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn new(v: Vec<u8>) -> Secret {
        Secret(v)
    }
    pub fn from_str(s: &str) -> Secret {
        Secret(s.as_bytes().to_vec())
    }
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or("")
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// Overwrite a buffer in a way the optimiser keeps.
pub fn wipe(v: &mut [u8]) {
    for b in v.iter_mut() {
        // SAFETY: b is a valid, aligned, exclusive reference.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// Constant-time comparison of equal-length byte strings (length is not secret).
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Fill a buffer from the kernel CSPRNG (getrandom(2), falling back to /dev/urandom).
pub fn fill_random(buf: &mut [u8]) -> io::Result<()> {
    let mut done = 0;
    while done < buf.len() {
        // SAFETY: the pointer and length describe the unfilled tail of buf.
        let n = unsafe { libc::getrandom(buf[done..].as_mut_ptr().cast(), buf.len() - done, 0) };
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            let mut f = fs::File::open("/dev/urandom")?;
            return io::Read::read_exact(&mut f, &mut buf[done..]);
        }
        done += n as usize;
    }
    Ok(())
}

/// A fresh code: CODE_LEN symbols, uniform over ALPHABET (rejection sampling, no modulo bias).
pub fn new_code() -> io::Result<Secret> {
    let limit = (256 / ALPHABET.len() * ALPHABET.len()) as u8; // 248
    let mut out = Vec::with_capacity(CODE_LEN);
    let mut buf = [0u8; 32];
    while out.len() < CODE_LEN {
        fill_random(&mut buf)?;
        for &b in &buf {
            if b < limit && out.len() < CODE_LEN {
                out.push(ALPHABET[b as usize % ALPHABET.len()]);
            }
        }
    }
    wipe(&mut buf);
    Ok(Secret(out))
}

/// Upper-case letters and digits only, so "abcd efgh" and "ABCD-EFGH" are the same code.
pub fn normalize(input: &str) -> Secret {
    Secret(
        input
            .bytes()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_uppercase())
            .collect(),
    )
}

/// XXXX-XXXX for display.
pub fn display(code: &Secret) -> String {
    let s = code.as_str();
    if s.len() == CODE_LEN {
        format!("{}-{}", &s[..4], &s[4..])
    } else {
        s.to_string()
    }
}

// ------------------------------------------------------------------ files

/// Write a file atomically and durably: unique temp file (mode), fsync, rename, fsync the
/// directory. Concurrent writers never share a temp file, so one cannot rename the other's
/// away. For long-lived secrets such as the console token.
pub fn atomic_write(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    replace_file(path, bytes, mode, true)
}

/// Like atomic_write, but without the fsyncs, for short-lived state (the pairing code).
/// Readers still see the old or the new file, never a mix. On a busy SD card an fsync can
/// wait tens of seconds for the ext4 journal, which must not stall pairing.
pub fn atomic_replace(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    replace_file(path, bytes, mode, false)
}

fn replace_file(path: &Path, bytes: &[u8], mode: u32, durable: bool) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let mut salt = [0u8; 6];
    fill_random(&mut salt)?;
    let salt: String = salt.iter().map(|b| format!("{b:02x}")).collect();
    let tmp = dir.join(format!(".{name}.{}.{salt}.tmp", std::process::id()));
    let res = (|| {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&tmp)?;
        f.write_all(bytes)?;
        if durable {
            f.sync_all()?;
        }
        drop(f);
        fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
        fs::rename(&tmp, path)?;
        if durable {
            if let Ok(d) = fs::File::open(dir) {
                let _ = d.sync_all();
            }
        }
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

/// Exclusive flock on a lock file, released on drop. Waits at most LOCK_WAIT.
struct FileLock(fs::File);

impl FileLock {
    fn acquire(path: &Path) -> io::Result<FileLock> {
        if let Some(d) = path.parent() {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(d)?;
        }
        let f = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)?;
        let start = Instant::now();
        loop {
            // SAFETY: f is an open file descriptor owned by this function.
            if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                return Ok(FileLock(f));
            }
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(libc::EWOULDBLOCK) && e.kind() != io::ErrorKind::Interrupted
            {
                return Err(e);
            }
            if start.elapsed() >= LOCK_WAIT {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "pairing state is busy",
                ));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        // SAFETY: the descriptor is still open; closing it would also release the lock.
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

// ------------------------------------------------------------------ state

/// The persisted pending code.
struct Record {
    code: Secret,
    issued: u64,
    expires: u64,
    fails: u32,
}

impl Record {
    fn encode(&self) -> Secret {
        Secret(
            format!(
                "v2 {} {} {} {}
",
                self.code.as_str(),
                self.issued,
                self.expires,
                self.fails
            )
            .into_bytes(),
        )
    }

    /// v2 "v2 CODE ISSUED EXPIRES FAILS", or the older "CODE EXPIRES". None if malformed or
    /// implausible (wrong length or alphabet, or an expiry further out than one TTL).
    fn decode(raw: &[u8]) -> Option<Record> {
        let s = std::str::from_utf8(raw).ok()?;
        let f: Vec<&str> = s.split_whitespace().collect();
        let (code, issued, expires, fails) = match f.as_slice() {
            ["v2", c, i, e, n] => (*c, i.parse().ok()?, e.parse().ok()?, n.parse().ok()?),
            [c, e] => {
                let e: u64 = e.parse().ok()?;
                (*c, e.saturating_sub(TTL_SECS), e, 0)
            }
            _ => return None,
        };
        let code = normalize(code);
        if code.len() != CODE_LEN || !code.0.iter().all(|c| ALPHABET.contains(c)) {
            return None;
        }
        if expires < issued || expires - issued > TTL_SECS {
            return None;
        }
        Some(Record {
            code,
            issued,
            expires,
            fails,
        })
    }
}

/// Public view of the state. Never contains the code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Pending { expires: u64, fails: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueMode {
    /// Return the active code if it has REUSE_MIN_SECS left, else make a new one.
    Reuse,
    /// Always replace the active code.
    Rotate,
}

#[derive(Debug)]
pub struct Issued {
    pub code: Secret,
    pub expires: u64,
    pub reused: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deny {
    /// No code is active (never issued, used, cancelled, expired or burned).
    NoCode,
    /// The code ran out of time; it is now removed.
    Expired,
    /// Wrong code. burned: this miss used up the code's budget and it was destroyed.
    Wrong { burned: bool },
    /// Too many wrong codes from this address.
    SourceLocked { retry_after: u64 },
}

impl Deny {
    pub fn message(&self) -> &'static str {
        match self {
            Deny::NoCode => "no pairing code is active",
            Deny::Expired => "pairing code expired",
            Deny::Wrong { burned: false } => "pairing code not accepted",
            Deny::Wrong { burned: true } => {
                "pairing code not accepted; it was destroyed after too many wrong tries"
            }
            Deny::SourceLocked { .. } => {
                "too many wrong pairing codes from this address; try again later"
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Redeem {
    Accepted,
    Denied(Deny),
}

#[derive(Clone, Copy)]
struct SourceState {
    fails: u32,
    locked_until: u64,
    last: u64,
}

/// The enrollment store. One per daemon (it holds the per-source budgets); the CLI makes a
/// short-lived one. All methods take the current Unix time so tests can drive the clock.
pub struct Store {
    path: PathBuf,
    lock: PathBuf,
    sources: Mutex<HashMap<Option<IpAddr>, SourceState>>,
}

impl Store {
    pub fn new(path: impl Into<PathBuf>) -> Store {
        let path = path.into();
        let lock = path.with_extension("lock");
        Store {
            path,
            lock,
            sources: Mutex::new(HashMap::new()),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Forget every per-source failure budget and lockout (recovery soft reset).
    pub fn forget_sources(&self) {
        self.sources
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    /// Load the record, removing it when missing, corrupt or expired. Caller holds the lock.
    fn load(&self, now: u64) -> io::Result<(Option<Record>, bool)> {
        let raw = match fs::read(&self.path) {
            Ok(v) => Secret(v),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((None, false)),
            Err(e) => return Err(e),
        };
        match Record::decode(&raw.0) {
            None => {
                self.remove()?;
                Ok((None, false))
            }
            Some(r) if now > r.expires => {
                self.remove()?;
                Ok((None, true))
            }
            Some(r) => Ok((Some(r), false)),
        }
    }

    fn save(&self, r: &Record) -> io::Result<()> {
        atomic_replace(&self.path, &r.encode().0, 0o600)
    }

    fn remove(&self) -> io::Result<()> {
        match fs::remove_file(&self.path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    pub fn status(&self, now: u64) -> io::Result<Phase> {
        let _l = FileLock::acquire(&self.lock)?;
        Ok(match self.load(now)?.0 {
            Some(r) => Phase::Pending {
                expires: r.expires,
                fails: r.fails,
            },
            None => Phase::Idle,
        })
    }

    /// Show a code. Reuse is idempotent: repeated calls return the same active code.
    pub fn issue(&self, mode: IssueMode, now: u64) -> io::Result<Issued> {
        let _l = FileLock::acquire(&self.lock)?;
        if mode == IssueMode::Reuse {
            if let (Some(r), _) = self.load(now)? {
                if r.expires.saturating_sub(now) >= REUSE_MIN_SECS {
                    return Ok(Issued {
                        code: Secret(r.code.0.clone()),
                        expires: r.expires,
                        reused: true,
                    });
                }
            }
        }
        let r = Record {
            code: new_code()?,
            issued: now,
            expires: now + TTL_SECS,
            fails: 0,
        };
        self.save(&r)?;
        Ok(Issued {
            code: Secret(r.code.0.clone()),
            expires: r.expires,
            reused: false,
        })
    }

    /// Withdraw the active code. Ok(true) if there was one.
    pub fn cancel(&self, now: u64) -> io::Result<bool> {
        let _l = FileLock::acquire(&self.lock)?;
        let had = self.load(now)?.0.is_some();
        self.remove()?;
        Ok(had)
    }

    /// Check a typed or scanned code. On Accepted the code is already removed from disk
    /// (single use); if removal fails this returns Err and the caller must not release the
    /// token.
    pub fn redeem(&self, input: &str, source: Option<IpAddr>, now: u64) -> io::Result<Redeem> {
        if let Some(retry_after) = self.locked(source, now) {
            return Ok(Redeem::Denied(Deny::SourceLocked { retry_after }));
        }
        let _l = FileLock::acquire(&self.lock)?;
        let (rec, expired) = self.load(now)?;
        let Some(mut rec) = rec else {
            return Ok(Redeem::Denied(if expired {
                Deny::Expired
            } else {
                Deny::NoCode
            }));
        };
        let typed = if input.len() > MAX_INPUT {
            Secret(Vec::new())
        } else {
            normalize(input)
        };
        if ct_eq(&typed.0, &rec.code.0) {
            self.remove()?;
            self.clear_source(source);
            return Ok(Redeem::Accepted);
        }
        self.note_fail(source, now);
        rec.fails += 1;
        if rec.fails >= MAX_FAILS_PER_CODE {
            self.remove()?;
            return Ok(Redeem::Denied(Deny::Wrong { burned: true }));
        }
        self.save(&rec)?;
        Ok(Redeem::Denied(Deny::Wrong { burned: false }))
    }

    fn sources(&self) -> std::sync::MutexGuard<'_, HashMap<Option<IpAddr>, SourceState>> {
        self.sources.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn locked(&self, source: Option<IpAddr>, now: u64) -> Option<u64> {
        let g = self.sources();
        let s = g.get(&source)?;
        (s.locked_until > now).then(|| s.locked_until - now)
    }

    fn note_fail(&self, source: Option<IpAddr>, now: u64) {
        let mut g = self.sources();
        if g.len() >= MAX_SOURCES && !g.contains_key(&source) {
            if let Some(oldest) = g.iter().min_by_key(|(_, s)| s.last).map(|(k, _)| *k) {
                g.remove(&oldest);
            }
        }
        let s = g.entry(source).or_insert(SourceState {
            fails: 0,
            locked_until: 0,
            last: now,
        });
        if s.locked_until != 0 && s.locked_until <= now {
            s.fails = 0;
            s.locked_until = 0;
        }
        s.fails += 1;
        s.last = now;
        if s.fails >= MAX_FAILS_PER_SOURCE {
            s.locked_until = now + SOURCE_LOCKOUT_SECS;
        }
    }

    fn clear_source(&self, source: Option<IpAddr>) {
        self.sources().remove(&source);
    }
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn tmpdir(tag: &str) -> PathBuf {
        let mut b = [0u8; 6];
        fill_random(&mut b).unwrap();
        let d = std::env::temp_dir().join(format!(
            "tbase-enroll-{tag}-{}-{}",
            std::process::id(),
            b.iter().map(|x| format!("{x:02x}")).collect::<String>()
        ));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn store(tag: &str) -> Store {
        Store::new(tmpdir(tag).join("pair-code"))
    }

    fn ip(n: u8) -> Option<IpAddr> {
        Some(IpAddr::from([10, 0, 0, n]))
    }

    const T0: u64 = 1_800_000_000;

    #[test]
    fn codes_are_well_formed_and_distinct() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..500 {
            let c = new_code().unwrap();
            assert_eq!(c.len(), CODE_LEN);
            assert!(c.0.iter().all(|b| ALPHABET.contains(b)));
            assert!(seen.insert(c.as_str().to_string()));
        }
    }

    #[test]
    fn symbols_are_roughly_uniform() {
        let mut counts = [0u32; 31];
        for _ in 0..2000 {
            for b in new_code().unwrap().0.iter() {
                counts[ALPHABET.iter().position(|a| a == b).unwrap()] += 1;
            }
        }
        // 16000 draws, 516 expected per symbol; modulo bias would push 8 symbols ~3 % high.
        for c in counts {
            assert!((400..640).contains(&c), "{counts:?}");
        }
    }

    #[test]
    fn normalize_and_display() {
        assert_eq!(normalize(" abcd-efgh ").as_str(), "ABCDEFGH");
        assert_eq!(display(&normalize("ABCDEFGH")), "ABCD-EFGH");
        assert!(ct_eq(b"ABC", b"ABC"));
        assert!(!ct_eq(b"ABC", b"ABD"));
        assert!(!ct_eq(b"ABC", b"ABCD"));
        assert_eq!(format!("{:?}", normalize("SECRET")), "Secret(..)");
    }

    #[test]
    fn idle_to_pending_to_redeemed() {
        let s = store("happy");
        assert_eq!(s.status(T0).unwrap(), Phase::Idle);
        let i = s.issue(IssueMode::Reuse, T0).unwrap();
        assert!(!i.reused);
        assert_eq!(
            s.status(T0).unwrap(),
            Phase::Pending {
                expires: T0 + TTL_SECS,
                fails: 0
            }
        );
        let mode = fs::metadata(s.path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(
            s.redeem(&display(&i.code).to_lowercase(), ip(1), T0 + 5)
                .unwrap(),
            Redeem::Accepted
        );
        assert_eq!(s.status(T0 + 5).unwrap(), Phase::Idle);
        assert!(!s.path().exists());
    }

    #[test]
    fn replay_is_rejected() {
        let s = store("replay");
        let i = s.issue(IssueMode::Rotate, T0).unwrap();
        assert_eq!(
            s.redeem(i.code.as_str(), ip(1), T0).unwrap(),
            Redeem::Accepted
        );
        assert_eq!(
            s.redeem(i.code.as_str(), ip(1), T0).unwrap(),
            Redeem::Denied(Deny::NoCode)
        );
        assert_eq!(
            s.redeem(i.code.as_str(), ip(2), T0).unwrap(),
            Redeem::Denied(Deny::NoCode)
        );
    }

    #[test]
    fn repeated_show_reuses_then_rotates_near_expiry() {
        let s = store("reuse");
        let a = s.issue(IssueMode::Reuse, T0).unwrap();
        for k in 0..10 {
            let b = s.issue(IssueMode::Reuse, T0 + k).unwrap();
            assert!(b.reused);
            assert_eq!(b.code.as_str(), a.code.as_str());
            assert_eq!(b.expires, a.expires);
        }
        let late = T0 + TTL_SECS - REUSE_MIN_SECS + 1;
        let c = s.issue(IssueMode::Reuse, late).unwrap();
        assert!(!c.reused);
        assert_ne!(c.code.as_str(), a.code.as_str());
        assert_eq!(c.expires, late + TTL_SECS);
        // the replaced code no longer works
        assert_eq!(
            s.redeem(a.code.as_str(), ip(1), late).unwrap(),
            Redeem::Denied(Deny::Wrong { burned: false })
        );
        assert_eq!(
            s.redeem(c.code.as_str(), ip(2), late).unwrap(),
            Redeem::Accepted
        );
    }

    #[test]
    fn rotate_replaces_and_resets_fails() {
        let s = store("rotate");
        let a = s.issue(IssueMode::Rotate, T0).unwrap();
        let _ = s.redeem("ZZZZZZZZ", ip(1), T0).unwrap();
        let b = s.issue(IssueMode::Rotate, T0 + 1).unwrap();
        assert_ne!(a.code.as_str(), b.code.as_str());
        assert_eq!(
            s.status(T0 + 1).unwrap(),
            Phase::Pending {
                expires: T0 + 1 + TTL_SECS,
                fails: 0
            }
        );
    }

    #[test]
    fn expiry_is_enforced() {
        let s = store("expiry");
        let i = s.issue(IssueMode::Rotate, T0).unwrap();
        assert_eq!(
            s.redeem(i.code.as_str(), ip(1), T0 + TTL_SECS + 1).unwrap(),
            Redeem::Denied(Deny::Expired)
        );
        assert!(!s.path().exists());
        assert_eq!(
            s.redeem(i.code.as_str(), ip(1), T0 + TTL_SECS + 2).unwrap(),
            Redeem::Denied(Deny::NoCode)
        );
        // exactly at the expiry second it is still valid
        let j = s.issue(IssueMode::Rotate, T0).unwrap();
        assert_eq!(
            s.redeem(j.code.as_str(), ip(1), T0 + TTL_SECS).unwrap(),
            Redeem::Accepted
        );
    }

    #[test]
    fn per_source_lockout_does_not_burn_code_for_others() {
        let s = store("source");
        let i = s.issue(IssueMode::Rotate, T0).unwrap();
        for _ in 0..MAX_FAILS_PER_SOURCE {
            assert_eq!(
                s.redeem("WRONGWRO", ip(9), T0).unwrap(),
                Redeem::Denied(Deny::Wrong { burned: false })
            );
        }
        // locked out, even with the right code
        match s.redeem(i.code.as_str(), ip(9), T0 + 1).unwrap() {
            Redeem::Denied(Deny::SourceLocked { retry_after }) => {
                assert_eq!(retry_after, SOURCE_LOCKOUT_SECS - 1)
            }
            r => panic!("{r:?}"),
        }
        // another device still pairs
        assert_eq!(
            s.redeem(i.code.as_str(), ip(10), T0 + 2).unwrap(),
            Redeem::Accepted
        );
        // lockout ends
        let j = s
            .issue(IssueMode::Rotate, T0 + SOURCE_LOCKOUT_SECS + 1)
            .unwrap();
        assert_eq!(
            s.redeem(j.code.as_str(), ip(9), T0 + SOURCE_LOCKOUT_SECS + 1)
                .unwrap(),
            Redeem::Accepted
        );
    }

    #[test]
    fn per_code_backstop_burns_code() {
        let s = store("burn");
        let i = s.issue(IssueMode::Rotate, T0).unwrap();
        let mut last = None;
        for n in 0..MAX_FAILS_PER_CODE {
            // spread over many addresses so the per-source limit never trips
            last = Some(s.redeem("WRONGWRO", ip((n / 2) as u8 + 1), T0).unwrap());
        }
        assert_eq!(last, Some(Redeem::Denied(Deny::Wrong { burned: true })));
        assert_eq!(s.status(T0).unwrap(), Phase::Idle);
        assert_eq!(
            s.redeem(i.code.as_str(), ip(200), T0).unwrap(),
            Redeem::Denied(Deny::NoCode)
        );
    }

    #[test]
    fn fail_count_survives_restart() {
        let dir = tmpdir("restart");
        let path = dir.join("pair-code");
        let i = Store::new(&path).issue(IssueMode::Rotate, T0).unwrap();
        for n in 0..3 {
            let _ = Store::new(&path).redeem("WRONGWRO", ip(n + 1), T0).unwrap();
        }
        let s = Store::new(&path); // a new daemon
        assert_eq!(
            s.status(T0).unwrap(),
            Phase::Pending {
                expires: T0 + TTL_SECS,
                fails: 3
            }
        );
        assert_eq!(
            s.redeem(i.code.as_str(), ip(50), T0).unwrap(),
            Redeem::Accepted
        );
    }

    #[test]
    fn cancel_returns_to_idle() {
        let s = store("cancel");
        assert!(!s.cancel(T0).unwrap());
        let i = s.issue(IssueMode::Rotate, T0).unwrap();
        assert!(s.cancel(T0).unwrap());
        assert_eq!(
            s.redeem(i.code.as_str(), ip(1), T0).unwrap(),
            Redeem::Denied(Deny::NoCode)
        );
    }

    #[test]
    fn corrupt_or_tampered_files_recover_to_idle() {
        let s = store("corrupt");
        for bad in [
            &b""[..],
            b"garbage",
            b"v2 SHORT 1 2 0",
            b"v2 ABCDEFG0 1800000000 1800000300 0", // 0 is not in the alphabet
            b"v2 ABCDEFGH 1800000000 1900000000 0", // expiry far beyond one TTL
            b"v2 ABCDEFGH 1800000300 1800000000 0", // expiry before issue
            &[0xff, 0xfe, 0x00][..],
        ] {
            fs::write(s.path(), bad).unwrap();
            assert_eq!(
                s.status(T0).unwrap(),
                Phase::Idle,
                "{:?}",
                String::from_utf8_lossy(bad)
            );
            assert!(!s.path().exists());
            assert_eq!(
                s.redeem("ABCDEFGH", ip(1), T0).unwrap(),
                Redeem::Denied(Deny::NoCode)
            );
        }
        // and a new code can be issued afterwards
        let i = s.issue(IssueMode::Reuse, T0).unwrap();
        assert!(!i.reused);
    }

    #[test]
    fn legacy_v1_file_is_honoured() {
        let s = store("v1");
        fs::write(
            s.path(),
            format!(
                "ABCDEFGH {}
",
                T0 + 100
            ),
        )
        .unwrap();
        assert_eq!(
            s.status(T0).unwrap(),
            Phase::Pending {
                expires: T0 + 100,
                fails: 0
            }
        );
        assert_eq!(s.redeem("abcd-efgh", ip(1), T0).unwrap(), Redeem::Accepted);
    }

    #[test]
    fn oversized_input_is_a_plain_miss() {
        let s = store("big");
        let _ = s.issue(IssueMode::Rotate, T0).unwrap();
        let huge = "A".repeat(10_000);
        assert_eq!(
            s.redeem(&huge, ip(1), T0).unwrap(),
            Redeem::Denied(Deny::Wrong { burned: false })
        );
    }

    #[test]
    fn concurrent_show_is_consistent_and_leaves_no_temp_files() {
        let dir = tmpdir("concurrent");
        let s = Arc::new(Store::new(dir.join("pair-code")));
        let hs: Vec<_> = (0..16)
            .map(|_| {
                let s = s.clone();
                std::thread::spawn(move || {
                    s.issue(IssueMode::Reuse, T0)
                        .unwrap()
                        .code
                        .as_str()
                        .to_string()
                })
            })
            .collect();
        let codes: Vec<String> = hs.into_iter().map(|h| h.join().unwrap()).collect();
        assert!(codes.iter().all(|c| c == &codes[0]), "{codes:?}");
        // the code every caller saw is the one that works
        assert_eq!(s.redeem(&codes[0], ip(1), T0).unwrap(), Redeem::Accepted);
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn concurrent_rotate_last_writer_wins_cleanly() {
        let dir = tmpdir("rot2");
        let s = Arc::new(Store::new(dir.join("pair-code")));
        let hs: Vec<_> = (0..16)
            .map(|_| {
                let s = s.clone();
                std::thread::spawn(move || s.issue(IssueMode::Rotate, T0).is_ok())
            })
            .collect();
        assert!(hs.into_iter().all(|h| h.join().unwrap()));
        assert!(matches!(s.status(T0).unwrap(), Phase::Pending { .. }));
    }

    #[test]
    fn concurrent_redeem_accepts_exactly_once() {
        let dir = tmpdir("race");
        let s = Arc::new(Store::new(dir.join("pair-code")));
        let code = s
            .issue(IssueMode::Rotate, T0)
            .unwrap()
            .code
            .as_str()
            .to_string();
        let hs: Vec<_> = (0..12u8)
            .map(|n| {
                let (s, code) = (s.clone(), code.clone());
                std::thread::spawn(move || s.redeem(&code, ip(n + 1), T0).unwrap())
            })
            .collect();
        let ok = hs
            .into_iter()
            .filter(|_| true)
            .map(|h| h.join().unwrap())
            .filter(|r| *r == Redeem::Accepted)
            .count();
        assert_eq!(ok, 1);
    }

    #[test]
    fn lock_is_released_after_each_operation() {
        let s = store("lock");
        for k in 0..50 {
            let _ = s.issue(IssueMode::Rotate, T0 + k).unwrap();
            let _ = s.status(T0 + k).unwrap();
        }
        // a second store on the same files (the CLI) is not blocked
        let other = Store::new(s.path());
        assert!(matches!(
            other.status(T0 + 50).unwrap(),
            Phase::Pending { .. }
        ));
    }

    #[test]
    fn source_table_is_bounded() {
        let s = store("bounded");
        let _ = s.issue(IssueMode::Rotate, T0).unwrap();
        for n in 0..(MAX_SOURCES as u32 + 40) {
            let a = IpAddr::from([10, 1, (n >> 8) as u8, n as u8]);
            s.note_fail(Some(a), T0 + n as u64);
        }
        assert!(s.sources().len() <= MAX_SOURCES);
    }

    #[test]
    fn atomic_write_sets_mode_and_replaces() {
        let d = tmpdir("aw");
        let p = d.join("f");
        atomic_write(&p, b"one", 0o600).unwrap();
        atomic_write(&p, b"two", 0o600).unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"two");
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
        atomic_replace(&p, b"three", 0o600).unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"three");
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn wipe_clears() {
        let mut v = b"secret".to_vec();
        wipe(&mut v);
        assert!(v.iter().all(|b| *b == 0));
    }
}
