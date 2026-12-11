use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::sys;

const POLL: Duration = Duration::from_millis(5);

pub struct Capture<'a> {
    pub argv: &'a [String],
    pub cwd: &'a Path,
    pub env: &'a [(String, String)],
    pub timeout: Duration,
    pub limit: usize,
}

/// Runs a short command without a terminal and returns its output, killing its whole process group at the deadline.
///
/// # Arguments
/// * `request` - The command line, folder, extra environment, deadline and output cap.
///
/// # Returns
/// The output of a successful run, or the first `limit` bytes of a longer one; `None` on failure or timeout.
pub fn capture(request: &Capture<'_>) -> Option<Vec<u8>> {
    let (program, args) = request.argv.split_first()?;
    let started = Instant::now();
    let mut child = Command::new(program)
        .args(args)
        .current_dir(request.cwd)
        .envs(request.env.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .ok()?;
    let group = i32::try_from(child.id()).ok()?;
    let stdout = child.stdout.take()?;
    let limit = u64::try_from(request.limit).unwrap_or(u64::MAX);
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut output = Vec::new();
        let read = stdout.take(limit).read_to_end(&mut output).is_ok();
        sender.send(read.then_some(output)).ok();
    });
    let deadline = started + request.timeout;
    let success = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < deadline => thread::sleep(POLL),
            _ => {
                sys::signal_group(group, libc::SIGKILL).ok();
                child.wait().ok();
                break false;
            }
        }
    };
    let remaining = deadline.saturating_duration_since(Instant::now());
    let output = match receiver.recv_timeout(remaining) {
        Ok(output) => output,
        Err(_) => {
            sys::signal_group(group, libc::SIGKILL).ok();
            receiver.recv().ok().flatten()
        }
    }?;
    let full = u64::try_from(output.len()).is_ok_and(|length| length >= limit);
    (success || full).then_some(output)
}
