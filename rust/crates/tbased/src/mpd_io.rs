// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! MPD UNIX-socket helpers: a timed connect probe, and classification of transient I/O errors.
//!
//! `zpod_mpd::Client::connect_default` uses a blocking `UnixStream::connect` with no timeout.
//! When MPD's listen backlog is full (it has stopped calling `accept()`), that connect waits
//! in `unix_wait_for_peer` until MPD accepts — forever, if the daemon's command loop is stuck.
//! Probe first with a non-blocking connect and a short poll, and only then open the client.

use std::io::ErrorKind;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;
use std::time::Duration;

use zpod_mpd::Error;

/// True for I/O that should be retried, not shown as "the player is gone".
pub fn is_transient(e: &Error) -> bool {
    match e {
        Error::Io(io) => is_transient_io(io.kind()),
        _ => false,
    }
}

pub fn is_transient_io(k: ErrorKind) -> bool {
    matches!(
        k,
        ErrorKind::WouldBlock
            | ErrorKind::TimedOut
            | ErrorKind::Interrupted
            | ErrorKind::ConnectionReset
            | ErrorKind::BrokenPipe
            | ErrorKind::UnexpectedEof
    )
}

/// Wait until a blocking `connect()` on this UNIX socket should not sit in `unix_wait_for_peer`.
/// Returns Ok(()) if a non-blocking connect finished (the socket is in the accept queue or
/// already accepted). The probe socket is closed before return, freeing the queue slot.
pub fn wait_connectable(path: &Path, timeout: Duration) -> std::io::Result<()> {
    let Some(path_c) = path.to_str().and_then(|s| std::ffi::CString::new(s).ok()) else {
        return Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            "bad socket path",
        ));
    };
    let fd = unsafe {
        libc::socket(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            0,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    let bytes = path_c.as_bytes_with_nul();
    if bytes.len() > addr.sun_path.len() {
        return Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            "socket path too long",
        ));
    }
    for (i, b) in bytes.iter().enumerate() {
        addr.sun_path[i] = *b as libc::c_char;
    }
    let rc = unsafe {
        libc::connect(
            fd.as_raw_fd(),
            &addr as *const _ as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_un>() as u32,
        )
    };
    if rc == 0 {
        return Ok(());
    }
    let err = std::io::Error::last_os_error();
    if err.kind() != ErrorKind::WouldBlock && err.raw_os_error() != Some(libc::EINPROGRESS) {
        return Err(err);
    }
    let mut pfd = libc::pollfd {
        fd: fd.as_raw_fd(),
        events: libc::POLLOUT,
        revents: 0,
    };
    let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
    let pr = unsafe { libc::poll(&mut pfd, 1, ms) };
    if pr < 0 {
        return Err(std::io::Error::last_os_error());
    }
    if pr == 0 {
        return Err(std::io::Error::new(
            ErrorKind::TimedOut,
            "mpd accept queue is full or the player is not accepting connections",
        ));
    }
    let mut soerr: libc::c_int = 0;
    let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
    let g = unsafe {
        libc::getsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_ERROR,
            &mut soerr as *mut _ as *mut libc::c_void,
            &mut len,
        )
    };
    if g < 0 {
        return Err(std::io::Error::last_os_error());
    }
    if soerr != 0 {
        return Err(std::io::Error::from_raw_os_error(soerr));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::time::Instant;

    #[test]
    fn transient_kinds() {
        assert!(is_transient(&Error::Io(std::io::Error::from_raw_os_error(
            libc::EAGAIN
        ))));
        assert!(is_transient(&Error::Io(std::io::Error::new(
            ErrorKind::TimedOut,
            "t"
        ))));
        assert!(!is_transient(&Error::Ack("ACK [5@0] {} no".into())));
        assert!(!is_transient(&Error::Io(std::io::Error::new(
            ErrorKind::NotFound,
            "missing"
        ))));
        assert!(!is_transient(&Error::Io(std::io::Error::new(
            ErrorKind::ConnectionRefused,
            "down"
        ))));
    }

    #[test]
    fn probe_succeeds_when_listener_accepts() {
        let dir = std::env::temp_dir().join(format!("tbase-mpd-io-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s");
        let listener = UnixListener::bind(&path).unwrap();
        let t = std::thread::spawn(move || {
            let _ = listener.accept();
        });
        wait_connectable(&path, Duration::from_secs(1)).unwrap();
        t.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn probe_fails_quickly_if_no_socket() {
        let path =
            std::env::temp_dir().join(format!("tbase-mpd-io-missing-{}-nope", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let t0 = Instant::now();
        let err = wait_connectable(&path, Duration::from_millis(200)).unwrap_err();
        assert!(
            t0.elapsed() < Duration::from_secs(1),
            "probe blocked too long: {:?}",
            t0.elapsed()
        );
        assert!(
            !is_transient_io(err.kind())
                || err.kind() == ErrorKind::NotFound
                || err.kind() == ErrorKind::ConnectionRefused,
            "{err:?}"
        );
    }
}
