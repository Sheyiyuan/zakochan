//! Low-level non-blocking, SIGPIPE-safe Wayland pipe I/O helpers for clipboard
//! and file drag-and-drop.

use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use smithay_client_toolkit::data_device_manager::WritePipe;

use crate::WaylandError;

/// Bounded clipboard read timeout (500ms) so a hung remote source cannot freeze
/// the main thread.
pub const CLIPBOARD_READ_TIMEOUT: Duration = Duration::from_millis(500);

/// Maximum clipboard read/write size (32 MiB).
pub const CLIPBOARD_MAX_BYTES: usize = 32 * 1024 * 1024;

/// Maximum time a detached pipe writer waits for a slow peer before aborting.
const PIPE_WRITE_TIMEOUT: Duration = Duration::from_secs(2);

/// Set `O_NONBLOCK` on a file descriptor.
pub fn set_nonblocking(fd: libc::c_int) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Block `SIGPIPE` on the current worker thread so a closed remote read pipe
/// returns `EPIPE` instead of terminating a foreign C/Go host process.
fn block_sigpipe_current_thread() {
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGPIPE);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
    }
}

/// Non-blocking, shutdown-aware, SIGPIPE-safe pipe writer passed into
/// `zako_core::clipboard::spawn_pipe_writer`.
pub struct SigpipeSafePipeWriter {
    pipe: WritePipe,
    shutdown: Arc<AtomicBool>,
    sigpipe_masked: bool,
    deadline: Instant,
}

impl SigpipeSafePipeWriter {
    pub fn new(pipe: WritePipe, shutdown: Arc<AtomicBool>) -> Self {
        let _ = set_nonblocking(pipe.as_fd().as_raw_fd());
        Self {
            pipe,
            shutdown,
            sigpipe_masked: false,
            deadline: Instant::now() + PIPE_WRITE_TIMEOUT,
        }
    }
}

impl Write for SigpipeSafePipeWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if !self.sigpipe_masked {
            block_sigpipe_current_thread();
            self.sigpipe_masked = true;
        }
        if buf.is_empty() {
            return Ok(0);
        }
        let fd = self.pipe.as_fd().as_raw_fd();
        loop {
            if self.shutdown.load(Ordering::Acquire) {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "clipboard writer shutting down",
                ));
            }
            let n = unsafe { libc::write(fd, buf.as_ptr().cast(), buf.len()) };
            if n >= 0 {
                return Ok(n as usize);
            }
            let err = io::Error::last_os_error();
            match err.raw_os_error() {
                Some(libc::EINTR) => continue,
                Some(libc::EAGAIN) => {
                    let now = Instant::now();
                    if now >= self.deadline {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "clipboard pipe write timed out",
                        ));
                    }
                    let wait_ms = self
                        .deadline
                        .saturating_duration_since(now)
                        .min(Duration::from_millis(50))
                        .as_millis() as libc::c_int;
                    let mut pfd = libc::pollfd {
                        fd,
                        events: libc::POLLOUT,
                        revents: 0,
                    };
                    let prc = unsafe { libc::poll(&mut pfd, 1, wait_ms.max(1)) };
                    if prc < 0 {
                        let perr = io::Error::last_os_error();
                        if perr.raw_os_error() == Some(libc::EINTR) {
                            continue;
                        }
                        return Err(perr);
                    }
                    if (pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                        return Err(io::Error::new(
                            io::ErrorKind::BrokenPipe,
                            "clipboard reader closed pipe",
                        ));
                    }
                }
                _ => return Err(err),
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Read all bytes from `fd` within `timeout` and capped at `max_bytes`.
pub fn read_fd_bounded(
    fd: BorrowedFd<'_>,
    timeout: Duration,
    max_bytes: usize,
) -> Result<Vec<u8>, WaylandError> {
    let raw_fd = fd.as_raw_fd();
    set_nonblocking(raw_fd)
        .map_err(|err| WaylandError::Backend(format!("clipboard fcntl failed: {err}")))?;

    let deadline = Instant::now() + timeout;
    let mut out = Vec::new();
    let mut chunk = [0u8; 16 * 1024];

    loop {
        let now = Instant::now();
        if now >= deadline {
            return Err(WaylandError::Backend("clipboard read timed out".into()));
        }
        let rem_ms = deadline
            .saturating_duration_since(now)
            .as_millis()
            .min(i32::MAX as u128) as libc::c_int;
        let mut pfd = libc::pollfd {
            fd: raw_fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, rem_ms.max(1)) };
        if rc < 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(WaylandError::Backend(format!("clipboard poll failed: {err}")));
        }
        if rc == 0 {
            return Err(WaylandError::Backend("clipboard read timed out".into()));
        }

        loop {
            let n = unsafe { libc::read(raw_fd, chunk.as_mut_ptr().cast(), chunk.len()) };
            if n == 0 {
                return Ok(out);
            }
            if n > 0 {
                let n = n as usize;
                if out.len().saturating_add(n) > max_bytes {
                    return Err(WaylandError::Backend(
                        "clipboard payload exceeds maximum size limit".into(),
                    ));
                }
                out.extend_from_slice(&chunk[..n]);
                continue;
            }
            let err = io::Error::last_os_error();
            match err.raw_os_error() {
                Some(libc::EINTR) => continue,
                Some(libc::EAGAIN) => break,
                _ => {
                    return Err(WaylandError::Backend(format!(
                        "clipboard read failed: {err}"
                    )));
                }
            }
        }
        if (pfd.revents & libc::POLLHUP) != 0 {
            return Ok(out);
        }
    }
}
