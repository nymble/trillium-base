// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! tbase-privd: the root side. Peer check, validation, dispatch with fixed program paths,
//! and one audit record per request on stderr (the journal).

use std::ffi::CString;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::*;

const MAX_REQUEST: u64 = 64 * 1024;
const MAX_CONNECTIONS: usize = 16;
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
static SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Peer {
    pub pid: i32,
    pub uid: u32,
    pub gid: u32,
}

/// The kernel's view of who is on the other end of the socket.
pub fn peer_of(s: &UnixStream) -> std::io::Result<Peer> {
    let mut c = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: getsockopt writes at most len bytes into c, which is a valid ucred.
    let r = unsafe {
        libc::getsockopt(
            s.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut c as *mut _ as *mut libc::c_void,
            &mut len,
        )
    };
    if r != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(Peer {
        pid: c.pid,
        uid: c.uid,
        gid: c.gid,
    })
}

/// uid and gid of an account, from the password database.
pub fn lookup_user(name: &str) -> Option<(u32, u32)> {
    let c = CString::new(name).ok()?;
    // SAFETY: getpwnam returns a pointer into static storage or null; we copy two integers.
    let p = unsafe { libc::getpwnam(c.as_ptr()) };
    if p.is_null() {
        return None;
    }
    // SAFETY: p is non-null and points at a passwd record.
    Some(unsafe { ((*p).pw_uid, (*p).pw_gid) })
}

/// The access policy: root, or the console's service account. Nobody else.
pub fn peer_allowed(peer: &Peer, service_uid: Option<u32>) -> bool {
    peer.uid == 0 || Some(peer.uid) == service_uid
}

/// The listening socket: from systemd (tbase-privd.socket) or bound here.
fn listener() -> std::io::Result<UnixListener> {
    let pid_ok = std::env::var("LISTEN_PID")
        .ok()
        .and_then(|p| p.parse::<u32>().ok())
        == Some(std::process::id());
    if pid_ok && std::env::var("LISTEN_FDS").ok().as_deref() == Some("1") {
        // SAFETY: systemd passed exactly one listening socket as fd 3.
        return Ok(unsafe { UnixListener::from_raw_fd(3) });
    }
    let dir = std::path::Path::new(SOCKET).parent().unwrap();
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755))?;
    let _ = std::fs::remove_file(SOCKET);
    let l = UnixListener::bind(SOCKET)?;
    let gid = lookup_user(SERVICE_USER).map(|x| x.1).unwrap_or(0);
    let c = CString::new(SOCKET).unwrap();
    // SAFETY: plain chown of a path we just created.
    unsafe { libc::chown(c.as_ptr(), 0, gid) };
    std::fs::set_permissions(SOCKET, std::fs::Permissions::from_mode(0o660))?;
    Ok(l)
}

pub fn serve() -> std::io::Result<()> {
    let l = listener()?;
    eprintln!(
        "tbase-privd {} listening on {SOCKET}",
        env!("CARGO_PKG_VERSION")
    );
    for s in l.incoming() {
        let Ok(s) = s else { continue };
        if ACTIVE.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
            let _ = reply(&s, &deny("busy", "too many requests at once"));
            continue;
        }
        ACTIVE.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(move || {
            handle(s);
            ACTIVE.fetch_sub(1, Ordering::SeqCst);
        });
    }
    Ok(())
}

fn deny(class: &str, error: &str) -> Value {
    json!({ "ok": false, "class": class, "error": error })
}

fn reply(mut s: &UnixStream, v: &Value) -> std::io::Result<()> {
    let mut b = serde_json::to_vec(v).unwrap_or_default();
    b.push(b'\n');
    s.write_all(&b)
}

fn clean_principal(p: &str) -> String {
    p.chars()
        .filter(|c| c.is_ascii_graphic())
        .take(128)
        .collect()
}

#[doc(hidden)]
pub fn clip_for_test(s: &str) -> String {
    clip(s, 512)
}

/// An audit record is one journal line: bound the attacker-controlled part.
fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut t: String = s.chars().take(max).collect();
    t.push_str("...[clipped]");
    t
}

fn audit(peer: &Peer, principal: &str, request: &str, out: &Value, started: Instant) {
    let mut rec = json!({
        "audit": "tbase-privd",
        "seq": SEQ.fetch_add(1, Ordering::SeqCst),
        "peer_uid": peer.uid,
        "peer_pid": peer.pid,
        "principal": clean_principal(principal),
        "request": clip(request, 512),
        "result": if out["ok"] == true { "ok" } else if out["class"] == "denied" { "denied" } else { "error" },
        "ms": started.elapsed().as_millis() as u64,
    });
    if out["ok"] != true {
        rec["error"] = out["error"].clone();
    }
    eprintln!("{rec}");
}

fn handle(s: UnixStream) {
    let started = Instant::now();
    let peer = match peer_of(&s) {
        Ok(p) => p,
        Err(_) => return,
    };
    let service = lookup_user(SERVICE_USER).map(|x| x.0);
    if !peer_allowed(&peer, service) {
        let out = deny("denied", "this account may not use the privileged helper");
        audit(&peer, "", "(not read)", &out, started);
        let _ = reply(&s, &out);
        return;
    }
    s.set_read_timeout(Some(Duration::from_secs(10))).ok();
    let mut line = String::new();
    if BufReader::new((&s).take(MAX_REQUEST))
        .read_line(&mut line)
        .is_err()
        || line.is_empty()
    {
        let out = deny("input", "no request");
        audit(&peer, "", "(unreadable)", &out, started);
        let _ = reply(&s, &out);
        return;
    }
    let env: Envelope = match serde_json::from_str(line.trim()) {
        Ok(e) => e,
        Err(e) => {
            let out = deny("input", &format!("not a request: {e}"));
            audit(&peer, "", "(unparsable)", &out, started);
            let _ = reply(&s, &out);
            return;
        }
    };
    let summary = env.request.summary();
    let out = match env.request.validate(env.secret.is_some()) {
        Err(e) => deny("denied", &e),
        Ok(()) => dispatch(&peer, &env),
    };
    audit(&peer, &env.principal, &summary, &out, started);
    let _ = reply(&s, &out);
}

/// Run a program with a fixed path, a clean environment and a deadline.
fn run(
    prog: &str,
    args: &[String],
    env: &[(&str, String)],
    stdin: Option<&str>,
    timeout: Duration,
) -> Result<(i32, String, String), String> {
    let mut c = Command::new(prog);
    c.args(args)
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LANG", "C.UTF-8")
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        c.env(k, v);
    }
    let mut child = c.spawn().map_err(|e| format!("{prog}: {e}"))?;
    if let (Some(text), Some(mut w)) = (stdin, child.stdin.take()) {
        let _ = w.write_all(text.as_bytes());
    }
    let pid = child.id() as i32;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(timeout) {
        Ok(Ok(o)) => Ok((
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )),
        Ok(Err(e)) => Err(format!("{prog}: {e}")),
        Err(_) => {
            // SAFETY: signal to our own child.
            unsafe { libc::kill(pid, libc::SIGKILL) };
            Err(format!(
                "{prog} took longer than {} s and was stopped",
                timeout.as_secs()
            ))
        }
    }
}

fn tail(s: &str) -> String {
    let t = s.trim();
    let n = t.chars().count();
    t.chars().skip(n.saturating_sub(400)).collect()
}

fn helper(
    prog: &str,
    args: Vec<String>,
    peer: &Peer,
    stdin: Option<&str>,
    timeout: Duration,
) -> Value {
    if !std::path::Path::new(prog).is_file() {
        return deny("unavailable", &format!("{prog} is not installed"));
    }
    // The helpers take the caller's uid/gid for mount ownership from SUDO_UID/SUDO_GID.
    let env = [
        ("SUDO_UID", peer.uid.to_string()),
        ("SUDO_GID", peer.gid.to_string()),
    ];
    match run(prog, &args, &env, stdin, timeout) {
        Err(e) => deny("other", &e),
        Ok((code, out, err)) => {
            let mut v: Value = serde_json::from_str(out.trim()).unwrap_or_else(|_| json!({ "error": if err.trim().is_empty() { "the helper gave no answer".to_string() } else { tail(&err) } }));
            if !v.is_object() {
                v = json!({ "result": v });
            }
            let ok = code == 0 && v["ok"] != false;
            v["ok"] = json!(ok);
            if !ok && v["class"].is_null() {
                v["class"] = json!("other");
            }
            if !ok && v["error"].is_null() {
                v["error"] = json!(tail(&err));
            }
            v
        }
    }
}

/// Rename the unit (validated by Request::validate). Same steps as tools/tbase-hostname.sh;
/// the stamp file stops the first-boot naming from running again.
fn set_hostname(name: &str) -> Value {
    let r = simple("/usr/bin/hostnamectl", &["set-hostname", name], 15);
    if r["ok"] != true {
        return r;
    }
    let hosts = std::fs::read_to_string("/etc/hosts").unwrap_or_default();
    let tmp = "/etc/hosts.tbase-tmp";
    if let Err(e) = std::fs::write(tmp, hosts_with_name(&hosts, name))
        .and_then(|_| std::fs::rename(tmp, "/etc/hosts"))
    {
        return deny("other", &format!("/etc/hosts: {e}"));
    }
    let _ = std::fs::create_dir_all("/var/lib/trillium");
    let _ = std::fs::write("/var/lib/trillium/hostname-set", format!("{name}\n"));
    let _ = simple(
        "/usr/bin/systemctl",
        &["try-restart", "avahi-daemon.service"],
        20,
    );
    json!({ "ok": true, "name": name })
}

fn simple(prog: &str, args: &[&str], timeout: u64) -> Value {
    let a: Vec<String> = args.iter().map(|x| x.to_string()).collect();
    match run(prog, &a, &[], None, Duration::from_secs(timeout)) {
        Ok((0, out, _)) => json!({ "ok": true, "output": tail(&out) }),
        Ok((_, out, err)) => deny(
            "other",
            &tail(if err.trim().is_empty() { &out } else { &err }),
        ),
        Err(e) => deny("other", &e),
    }
}

pub fn dispatch(peer: &Peer, env: &Envelope) -> Value {
    match &env.request {
        Request::Ping => {
            json!({ "ok": true, "version": env!("CARGO_PKG_VERSION"), "peer_uid": peer.uid })
        }
        Request::Storage { cmd } => {
            // The helper acts on any connected filesystem; the daemon keeps it off the system's.
            if let Some(e) = cmd
                .uuids()
                .into_iter()
                .find_map(|u| crate::drives::check_uuid(u).err())
            {
                return deny("denied", &e);
            }
            helper(
                STORAGE_HELPER,
                cmd.helper_args(),
                peer,
                None,
                Duration::from_secs(cmd.timeout_secs()),
            )
        }
        Request::Library { cmd } => {
            let stdin = if cmd.uses_secret() {
                Some(env.secret.as_deref().unwrap_or(""))
            } else {
                None
            };
            helper(
                LIBRARY_HELPER,
                cmd.helper_args(),
                peer,
                stdin,
                Duration::from_secs(180),
            )
        }
        Request::Unit { unit, action } => {
            let mut a: Vec<&str> = action.systemctl_args().to_vec();
            a.push(unit);
            simple("/usr/bin/systemctl", &a, 45)
        }
        Request::EeeShow => simple("/usr/sbin/ethtool", &["--show-eee", EEE_IFACE], 5),
        Request::EeeSet { on } => simple(
            "/usr/sbin/ethtool",
            &[
                "--set-eee",
                EEE_IFACE,
                "eee",
                if *on { "on" } else { "off" },
            ],
            10,
        ),
        Request::Uf2Mount { device, write } => uf2_mount(peer, device, *write),
        Request::Uf2Unmount { dir, lazy } => uf2_unmount(peer, dir, *lazy),
        Request::SystemInspect => system_inspect(),
        Request::InstallPlan { drive_id } => crate::install::plan_for(drive_id),
        Request::InstallArm {
            drive_id,
            plan_hash,
            erase_confirmed,
        } => crate::install::arm(drive_id, plan_hash, *erase_confirmed),
        Request::InstallStatus => crate::install::status(),
        Request::InstallCancel => crate::install::cancel(),
        Request::InstallRestart => crate::install::restart(),
        Request::SystemUpdateCheck { allow_downgrade } => crate::sysupdate::check(*allow_downgrade),
        Request::SystemUpdateApply {
            version,
            sha256,
            allow_downgrade,
        } => crate::sysupdate::apply(version, sha256, *allow_downgrade),
        Request::SystemUpdateStatus => crate::sysupdate::status(),
        Request::SystemUpdateTry => crate::sysupdate::try_now(),
        Request::SetHostname { name } => set_hostname(name),
    }
}

// ------------------------------------------------------------------------------ UF2 drives

/// The system disk report. Programs run through [run]: fixed path, clean environment, and a
/// deadline, so a hung drive cannot hold the daemon.
fn system_inspect() -> Value {
    let host = tbase_system::FsHost {
        root: std::path::PathBuf::from("/"),
        runner: |p: tbase_system::Program, args: &[&str]| {
            let prog = p.path();
            if !std::path::Path::new(prog).is_file() {
                return None;
            }
            let a: Vec<String> = args.iter().map(|x| x.to_string()).collect();
            run(prog, &a, &[], None, Duration::from_secs(20))
                .ok()
                .map(|(_, out, _)| out)
        },
    };
    let report = tbase_system::inspect(&host, &tbase_system::Layout::default());
    json!({ "ok": true, "report": report })
}

fn uf2_mount(peer: &Peer, device: &str, write: bool) -> Value {
    let name = device.trim_start_matches("/dev/");
    let meta = match std::fs::metadata(device) {
        Ok(m) => m,
        Err(e) => return deny("input", &format!("{device}: {e}")),
    };
    use std::os::unix::fs::FileTypeExt;
    if !meta.file_type().is_block_device() {
        return deny("input", &format!("{device} is not a block device"));
    }
    let sectors: u64 = std::fs::read_to_string(format!("/sys/class/block/{name}/size"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    let bytes = sectors * 512;
    if bytes == 0 || bytes > UF2_MAX_BYTES {
        return deny(
            "denied",
            &format!("{device} is {bytes} bytes: not a UF2 bootloader drive; nothing mounted"),
        );
    }
    let fstype = match run(
        "/usr/sbin/blkid",
        &[
            "-o".into(),
            "value".into(),
            "-s".into(),
            "TYPE".into(),
            device.into(),
        ],
        &[],
        None,
        Duration::from_secs(10),
    ) {
        Ok((0, out, _)) => out.trim().to_string(),
        _ => String::new(),
    };
    if fstype != "vfat" {
        return deny(
            "denied",
            &format!("{device} is not a FAT drive ({fstype}); nothing mounted"),
        );
    }
    if std::fs::create_dir_all(UF2_ROOT).is_err() {
        return deny("other", "cannot create the UF2 mount directory");
    }
    let _ = std::fs::set_permissions(UF2_ROOT, std::fs::Permissions::from_mode(0o755));
    let dir = format!(
        "{UF2_ROOT}/{name}-{}-{}",
        peer.pid.max(0),
        SEQ.fetch_add(1, Ordering::SeqCst)
    );
    if let Err(e) = std::fs::create_dir(&dir) {
        return deny("other", &format!("{dir}: {e}"));
    }
    let cdir = CString::new(dir.as_str()).unwrap();
    // SAFETY: chown of the directory we just created.
    unsafe { libc::chown(cdir.as_ptr(), peer.uid, peer.gid) };
    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    let mut flags = libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC | libc::MS_SYNCHRONOUS;
    if !write {
        flags |= libc::MS_RDONLY;
    }
    let data = CString::new(format!("uid={},gid={},umask=077", peer.uid, peer.gid)).unwrap();
    let src = CString::new(device).unwrap();
    let fs = CString::new("vfat").unwrap();
    // SAFETY: all pointers are valid NUL-terminated strings for the duration of the call.
    let r = unsafe {
        libc::mount(
            src.as_ptr(),
            cdir.as_ptr(),
            fs.as_ptr(),
            flags,
            data.as_ptr() as *const libc::c_void,
        )
    };
    if r != 0 {
        let e = std::io::Error::last_os_error();
        let _ = std::fs::remove_dir(&dir);
        return deny("mount", &format!("mount {device}: {e}"));
    }
    json!({ "ok": true, "dir": dir })
}

fn mounted_at(dir: &str) -> bool {
    std::fs::read_to_string("/proc/self/mountinfo")
        .map(|m| m.lines().any(|l| l.split(' ').nth(4) == Some(dir)))
        .unwrap_or(false)
}

fn uf2_unmount(peer: &Peer, dir: &str, lazy: bool) -> Value {
    if !mounted_at(dir) {
        let _ = std::fs::remove_dir(dir);
        return json!({ "ok": true, "note": "not mounted" });
    }
    // Only the account a drive was mounted for (or root) may unmount it.
    let owner = std::fs::metadata(dir).map(|m| m.uid()).unwrap_or(u32::MAX);
    if peer.uid != 0 && owner != peer.uid {
        return deny("denied", "that drive was not mounted for this account");
    }
    let c = CString::new(dir).unwrap();
    let mut flags = libc::UMOUNT_NOFOLLOW;
    if lazy {
        flags |= libc::MNT_DETACH;
    }
    // SAFETY: valid path string.
    let r = unsafe { libc::umount2(c.as_ptr(), flags) };
    if r != 0 {
        return deny(
            "busy",
            &format!("umount {dir}: {}", std::io::Error::last_os_error()),
        );
    }
    let _ = std::fs::remove_dir(dir);
    json!({ "ok": true })
}
