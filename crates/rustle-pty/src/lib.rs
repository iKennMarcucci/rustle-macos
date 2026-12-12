mod capture;
mod sys;

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread;

pub use capture::{Capture, capture};

const READ_BUFFER: usize = 64 * 1024;
const FALLBACK_SHELL: &str = "/bin/zsh";
const SIGNAL_EXIT_BASE: i32 = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PtySize {
    pub cols: u16,
    pub rows: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnSpec {
    pub program: PathBuf,
    pub argv0: Option<String>,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    pub env_remove: Vec<String>,
    pub clear_env: bool,
    pub size: PtySize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupSignal {
    Suspend,
    Continue,
    Terminate,
    Kill,
    Hangup,
}

pub type OutputCallback = Box<dyn FnMut(&[u8], &PtyWriter) + Send>;
pub type ClosedCallback = Box<dyn FnOnce() + Send>;
pub type ExitCallback = Box<dyn FnOnce(i32) + Send>;

pub struct PtyCallbacks {
    pub output: OutputCallback,
    pub closed: ClosedCallback,
    pub exited: ExitCallback,
}

#[derive(Clone)]
pub struct PtyWriter(Sender<Vec<u8>>);

impl PtyWriter {
    /// Queues bytes for the PTY; writes happen in order on the writer thread.
    ///
    /// # Arguments
    /// * `bytes` - The bytes to send to the program.
    ///
    /// # Returns
    /// False when the writer thread has stopped.
    pub fn write(&self, bytes: Vec<u8>) -> bool {
        bytes.is_empty() || self.0.send(bytes).is_ok()
    }
}

pub struct PtyHandle {
    master: OwnedFd,
    pid: i32,
    writer: PtyWriter,
    exited: Arc<AtomicBool>,
}

impl PtyHandle {
    /// Spawns a program on a new PTY and starts its reader, writer and waiter threads.
    ///
    /// # Arguments
    /// * `spec` - Program, arguments, environment, working directory and initial size.
    /// * `callbacks` - Receivers for output, end of output and exit status.
    ///
    /// # Returns
    /// A handle that writes to the PTY, resizes it and hangs it up on drop.
    ///
    /// # Errors
    /// Returns the OS error when the PTY cannot be opened or the program cannot start.
    pub fn spawn(spec: SpawnSpec, callbacks: PtyCallbacks) -> io::Result<Self> {
        let (master, slave) = sys::open_pty(spec.size)?;
        let mut child = build_command(&spec, slave)?.spawn()?;
        let pid = i32::try_from(child.id()).map_err(io::Error::other)?;
        let exited = Arc::new(AtomicBool::new(false));
        let (input, queue) = mpsc::channel::<Vec<u8>>();
        let writer = PtyWriter(input);
        let reply_writer = writer.clone();
        let PtyCallbacks {
            mut output,
            closed,
            exited: on_exit,
        } = callbacks;

        let mut reader = File::from(master.try_clone()?);
        spawn_thread("rustle-pty-read", move || {
            let mut buffer = vec![0u8; READ_BUFFER];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => output(&buffer[..count], &reply_writer),
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            closed();
        })?;

        let mut sink = File::from(master.try_clone()?);
        spawn_thread("rustle-pty-write", move || {
            while let Ok(bytes) = queue.recv() {
                if sink.write_all(&bytes).is_err() {
                    break;
                }
            }
        })?;

        let exited_flag = Arc::clone(&exited);
        spawn_thread("rustle-pty-wait", move || {
            let code = match child.wait() {
                Ok(status) => status
                    .code()
                    .or_else(|| status.signal().map(|signal| SIGNAL_EXIT_BASE + signal))
                    .unwrap_or(-1),
                Err(_) => -1,
            };
            exited_flag.store(true, Ordering::SeqCst);
            on_exit(code);
        })?;

        Ok(Self {
            master,
            pid,
            writer,
            exited,
        })
    }

    /// Queues bytes for the PTY; writes happen in order on the writer thread.
    ///
    /// # Arguments
    /// * `bytes` - The bytes to send to the program.
    ///
    /// # Returns
    /// False when the writer thread has stopped.
    pub fn write(&self, bytes: Vec<u8>) -> bool {
        self.writer.write(bytes)
    }

    /// Applies a new grid size, which delivers SIGWINCH to the foreground group.
    ///
    /// # Arguments
    /// * `size` - The new grid and cell size.
    ///
    /// # Errors
    /// Returns the OS error from `ioctl`.
    pub fn resize(&self, size: PtySize) -> io::Result<()> {
        sys::set_window_size(self.master.as_raw_fd(), size)
    }

    /// Returns the process id of the spawned program.
    ///
    /// # Returns
    /// The pid, which is also its session and process group id.
    pub fn pid(&self) -> i32 {
        self.pid
    }

    /// Tells whether the spawned program has exited.
    ///
    /// # Returns
    /// True once the waiter thread has reaped it.
    pub fn has_exited(&self) -> bool {
        self.exited.load(Ordering::SeqCst)
    }

    /// Returns the foreground process group of the PTY.
    ///
    /// # Returns
    /// The group id, or `None` when it cannot be read.
    pub fn foreground_group(&self) -> Option<i32> {
        sys::foreground_group(self.master.as_raw_fd())
    }

    /// Sends SIGHUP to the program's process group unless it has already exited.
    pub fn hangup(&self) {
        let _ = self.signal(GroupSignal::Hangup);
    }

    /// Sends a signal to every process of the program's group while the program is alive.
    ///
    /// # Arguments
    /// * `signal` - Which signal: SIGSTOP, SIGCONT, SIGTERM, SIGKILL or SIGHUP.
    ///
    /// # Errors
    /// Returns the OS error from `killpg`; a group that is gone or holds no process it may signal is not an error.
    pub fn signal(&self, signal: GroupSignal) -> io::Result<()> {
        if self.has_exited() {
            return Ok(());
        }
        let number = match signal {
            GroupSignal::Suspend => libc::SIGSTOP,
            GroupSignal::Continue => libc::SIGCONT,
            GroupSignal::Terminate => libc::SIGTERM,
            GroupSignal::Kill => libc::SIGKILL,
            GroupSignal::Hangup => libc::SIGHUP,
        };
        match sys::signal_group(self.pid, number) {
            Err(error) if matches!(error.raw_os_error(), Some(libc::ESRCH | libc::EPERM)) => Ok(()),
            other => other,
        }
    }
}

impl Drop for PtyHandle {
    fn drop(&mut self) {
        self.hangup();
    }
}

/// Builds the command that runs on the PTY slave.
///
/// # Arguments
/// * `spec` - The spawn specification.
/// * `slave` - The slave descriptor used as stdin, stdout and stderr.
///
/// # Returns
/// A command ready to spawn as a session leader owning the terminal.
///
/// # Errors
/// Returns the OS error when the slave descriptor cannot be duplicated.
fn build_command(spec: &SpawnSpec, slave: OwnedFd) -> io::Result<Command> {
    let mut command = Command::new(&spec.program);
    if let Some(argv0) = &spec.argv0 {
        command.arg0(argv0);
    }
    command.args(&spec.args).current_dir(&spec.cwd);
    if spec.clear_env {
        command.env_clear();
    }
    for key in &spec.env_remove {
        command.env_remove(key);
    }
    command.envs(spec.env.iter().map(|(key, value)| (key, value)));
    command
        .stdin(Stdio::from(slave.try_clone()?))
        .stdout(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave));
    #[allow(unsafe_code)]
    unsafe {
        command.pre_exec(sys::child_setup);
    }
    Ok(command)
}

/// Starts a named thread.
///
/// # Arguments
/// * `name` - Thread name shown in debuggers and crash logs.
/// * `body` - The thread body.
///
/// # Errors
/// Returns the OS error when the thread cannot be created.
fn spawn_thread(name: &str, body: impl FnOnce() + Send + 'static) -> io::Result<()> {
    thread::Builder::new()
        .name(name.to_string())
        .spawn(body)
        .map(|_| ())
}

/// Returns the user's login shell from the passwd database.
///
/// # Returns
/// The shell path, or `/bin/zsh` when it is missing or not executable.
pub fn user_shell() -> PathBuf {
    sys::passwd_entry()
        .map(|(shell, _)| shell)
        .filter(|shell| shell.is_absolute() && shell.exists())
        .unwrap_or_else(|| PathBuf::from(FALLBACK_SHELL))
}

/// Returns the user's home directory.
///
/// # Returns
/// `$HOME` when set, else the passwd entry, else `/`.
pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .or_else(|| sys::passwd_entry().map(|(_, home)| home))
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Builds the `argv[0]` that makes a shell start as a login shell.
///
/// # Arguments
/// * `shell` - Path of the shell binary.
///
/// # Returns
/// The file name prefixed with a dash, such as `-zsh`.
pub fn login_argv0(shell: &Path) -> String {
    let name = shell
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "sh".to_string());
    format!("-{name}")
}

/// Sends SIGHUP to a process group, ignoring a group that is gone or cannot be signaled.
///
/// # Arguments
/// * `group` - The process group id.
pub fn hangup_group(group: i32) {
    let _ = sys::signal_group(group, libc::SIGHUP);
}

/// Tells whether a process group still has a member.
///
/// # Arguments
/// * `group` - The process group id.
///
/// # Returns
/// True when `killpg(group, 0)` finds a process.
pub fn group_alive(group: i32) -> bool {
    sys::signal_group(group, 0).is_ok()
}

/// Tells whether a process id still refers to a live process.
///
/// # Arguments
/// * `pid` - The process id to probe.
///
/// # Returns
/// True when the process exists.
pub fn process_alive(pid: i32) -> bool {
    sys::process_alive(pid)
}
