#![allow(unsafe_code)]

use std::ffi::{CStr, OsString};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr;

use crate::PtySize;

const PASSWD_BUFFER: usize = 4096;
const SIGNAL_COUNT: libc::c_int = 32;
const MAX_DESCRIPTOR_SCAN: libc::rlim_t = 65_536;

/// Converts a pixel or cell count to the 16-bit field of a `winsize`.
///
/// # Arguments
/// * `value` - The count to convert.
///
/// # Returns
/// The value clamped to `u16::MAX`.
fn clamp_u16(value: u32) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

/// Builds the kernel window size for a PTY size.
///
/// # Arguments
/// * `size` - Grid and cell dimensions.
///
/// # Returns
/// The `winsize` with rows, columns and pixel extents.
fn winsize(size: PtySize) -> libc::winsize {
    libc::winsize {
        ws_row: size.rows,
        ws_col: size.cols,
        ws_xpixel: clamp_u16(u32::from(size.cols) * u32::from(size.cell_width)),
        ws_ypixel: clamp_u16(u32::from(size.rows) * u32::from(size.cell_height)),
    }
}

/// Turns a libc return code into an `io::Result`.
///
/// # Arguments
/// * `code` - The value returned by the libc call.
///
/// # Errors
/// Returns the last OS error when `code` is negative.
fn check(code: libc::c_int) -> io::Result<libc::c_int> {
    if code < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(code)
    }
}

/// Marks a descriptor close-on-exec.
///
/// # Arguments
/// * `fd` - The descriptor to mark.
///
/// # Errors
/// Returns the OS error from `fcntl`.
fn set_cloexec(fd: RawFd) -> io::Result<()> {
    let flags = check(unsafe { libc::fcntl(fd, libc::F_GETFD) })?;
    check(unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) })?;
    Ok(())
}

/// Opens a master/slave PTY pair with an initial window size.
///
/// # Arguments
/// * `size` - The initial grid and cell size.
///
/// # Returns
/// The master and slave descriptors, both close-on-exec.
///
/// # Errors
/// Returns the OS error from `openpty` or `fcntl`.
pub fn open_pty(size: PtySize) -> io::Result<(OwnedFd, OwnedFd)> {
    let mut master: RawFd = -1;
    let mut slave: RawFd = -1;
    let mut window = winsize(size);
    check(unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut window,
        )
    })?;
    let master = unsafe { OwnedFd::from_raw_fd(master) };
    let slave = unsafe { OwnedFd::from_raw_fd(slave) };
    set_cloexec(master.as_raw_fd())?;
    set_cloexec(slave.as_raw_fd())?;
    Ok((master, slave))
}

/// Applies a window size to a PTY, which signals SIGWINCH to its foreground group.
///
/// # Arguments
/// * `fd` - The master descriptor.
/// * `size` - The new grid and cell size.
///
/// # Errors
/// Returns the OS error from `ioctl`.
pub fn set_window_size(fd: RawFd, size: PtySize) -> io::Result<()> {
    let window = winsize(size);
    check(unsafe { libc::ioctl(fd, libc::TIOCSWINSZ, &window) })?;
    Ok(())
}

/// Prepares the forked child: new session, controlling terminal and default signal state.
///
/// # Errors
/// Returns the OS error from `setsid` or `ioctl`.
pub fn child_setup() -> io::Result<()> {
    check(unsafe { libc::setsid() })?;
    check(unsafe { libc::ioctl(libc::STDIN_FILENO, libc::TIOCSCTTY.into(), 0) })?;
    for signal in 1..SIGNAL_COUNT {
        if signal != libc::SIGKILL && signal != libc::SIGSTOP {
            unsafe { libc::signal(signal, libc::SIG_DFL) };
        }
    }
    let mut empty: libc::sigset_t = 0;
    unsafe {
        libc::sigemptyset(&mut empty);
        libc::sigprocmask(libc::SIG_SETMASK, &empty, ptr::null_mut());
    }
    close_inherited_descriptors();
    Ok(())
}

/// Marks every descriptor above stderr close-on-exec so the program inherits only stdio.
fn close_inherited_descriptors() {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    let highest = if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } == 0 {
        limit.rlim_cur.min(MAX_DESCRIPTOR_SCAN)
    } else {
        MAX_DESCRIPTOR_SCAN
    };
    let highest = libc::c_int::try_from(highest).unwrap_or(libc::c_int::MAX);
    for fd in (libc::STDERR_FILENO + 1)..highest {
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        if flags >= 0 && flags & libc::FD_CLOEXEC == 0 {
            unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) };
        }
    }
}

/// Returns the foreground process group of a terminal.
///
/// # Arguments
/// * `fd` - The master descriptor.
///
/// # Returns
/// The process group id, or `None` when it cannot be read.
pub fn foreground_group(fd: RawFd) -> Option<i32> {
    let group = unsafe { libc::tcgetpgrp(fd) };
    (group > 0).then_some(group)
}

/// Sends a signal to every process of a group.
///
/// # Arguments
/// * `group` - The process group id.
/// * `signal` - The signal number.
///
/// # Errors
/// Returns the OS error from `killpg`.
pub fn signal_group(group: i32, signal: libc::c_int) -> io::Result<()> {
    check(unsafe { libc::killpg(group, signal) })?;
    Ok(())
}

/// Tells whether a process exists and can be signaled.
///
/// # Arguments
/// * `pid` - The process id.
///
/// # Returns
/// True when `kill(pid, 0)` succeeds.
pub fn process_alive(pid: i32) -> bool {
    unsafe { libc::kill(pid, 0) == 0 }
}

/// Reads the current user's passwd entry.
///
/// # Returns
/// The login shell and home directory, or `None` when the entry is missing.
pub fn passwd_entry() -> Option<(PathBuf, PathBuf)> {
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buffer = vec![0 as libc::c_char; PASSWD_BUFFER];
    let mut result: *mut libc::passwd = ptr::null_mut();
    let code = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &mut entry,
            buffer.as_mut_ptr(),
            buffer.len(),
            &mut result,
        )
    };
    if code != 0 || result.is_null() || entry.pw_shell.is_null() || entry.pw_dir.is_null() {
        return None;
    }
    let shell = unsafe { CStr::from_ptr(entry.pw_shell) }
        .to_bytes()
        .to_vec();
    let home = unsafe { CStr::from_ptr(entry.pw_dir) }.to_bytes().to_vec();
    Some((
        PathBuf::from(OsString::from_vec(shell)),
        PathBuf::from(OsString::from_vec(home)),
    ))
}
