use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::StreamExt;
use futures::channel::mpsc::{self, UnboundedReceiver};
use rustle_jobs::MIN_MASKED_CHARS;
use rustle_session::{Redactor, recordable};
use rustle_term::{Block, encode_block};

use super::runner::{RunNotice, RunObserver};

pub struct NoticeReceiver {
    receiver: UnboundedReceiver<RunNotice>,
    pending: Arc<AtomicBool>,
}

/// Creates the observer a run reports through and the receiver that collects its notices.
///
/// # Returns
/// The observer, which sends one output notice until the receiver drains, and the receiver.
pub fn notices() -> (RunObserver, NoticeReceiver) {
    let (sender, receiver) = mpsc::unbounded();
    let pending = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&pending);
    let observer: RunObserver = Box::new(move |notice| {
        if notice == RunNotice::Output && flag.swap(true, Ordering::AcqRel) {
            return;
        }
        sender.unbounded_send(notice).ok();
    });
    (observer, NoticeReceiver { receiver, pending })
}

impl NoticeReceiver {
    /// Waits for the next notice.
    ///
    /// # Returns
    /// The notice, or `None` once the run thread is gone.
    pub async fn next(&mut self) -> Option<RunNotice> {
        self.receiver.next().await
    }

    /// Takes the waiting notices, then lets output signal again.
    ///
    /// # Arguments
    /// * `first` - The notice that woke the receiver.
    ///
    /// # Returns
    /// Every notice received so far, oldest first.
    pub fn drain(&mut self, first: RunNotice) -> Vec<RunNotice> {
        let mut notices = vec![first];
        while let Ok(notice) = self.receiver.try_recv() {
            notices.push(notice);
        }
        self.pending.swap(false, Ordering::AcqRel);
        notices
    }
}

/// Encodes a step attempt's block for the run log with secrets hidden.
///
/// # Arguments
/// * `block` - The attempt's finished block.
/// * `secrets` - The run's secret values; those shorter than four characters are left alone.
///
/// # Returns
/// The encoded block, cut to its last lines, with the session patterns and the secrets masked.
pub fn run_frame(block: &Block, secrets: &[String]) -> Vec<u8> {
    let mut block = recordable(block);
    let literals = secrets
        .iter()
        .filter(|secret| secret.chars().count() >= MIN_MASKED_CHARS)
        .cloned()
        .collect();
    Redactor::new(literals).block(&mut block);
    encode_block(&block)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use futures::executor::block_on;
    use rustle_core::color::Rgba;
    use rustle_jobs::State;
    use rustle_term::{GridSize, Palette, Terminal, decode_block};

    use super::*;

    fn block(output: &str) -> Block {
        let size = GridSize {
            columns: 80,
            rows: 10,
            cell_width: 8,
            cell_height: 16,
        };
        let palette = Palette {
            ansi: [Rgba::from_hex(0x808080); 16],
            foreground: Rgba::from_hex(0xE8EAED),
            background: Rgba::from_hex(0x0A0C0F),
            cursor: Rgba::from_hex(0x1597C1),
            link: Rgba::from_hex(0x3DB6E0),
        };
        let mut terminal = Terminal::new(size, palette, 100);
        terminal.begin_process_block("1/1 · echo ${RUSTLE_SECRET_token}", "/tmp");
        terminal.feed(output.as_bytes());
        terminal.finish();
        terminal.process_exited(0);
        terminal.blocks().last().cloned().unwrap()
    }

    #[test]
    fn output_notices_are_coalesced_and_others_kept_in_order() {
        let (mut observer, mut receiver) = notices();
        observer(RunNotice::Output);
        observer(RunNotice::Output);
        observer(RunNotice::Changed(State::Running {
            step: 0,
            attempt: 0,
        }));
        observer(RunNotice::Output);
        let first = block_on(receiver.next()).unwrap();
        assert_eq!(
            receiver.drain(first),
            vec![
                RunNotice::Output,
                RunNotice::Changed(State::Running {
                    step: 0,
                    attempt: 0
                })
            ]
        );
        observer(RunNotice::Output);
        let first = block_on(receiver.next()).unwrap();
        assert_eq!(receiver.drain(first), vec![RunNotice::Output]);
    }

    #[test]
    fn the_log_hides_secrets_and_known_token_shapes_but_keeps_short_values() {
        let frame = run_frame(
            &block(
                "token is hunter22 and pin abc\r\nkey ghp_abcdefghijklmnopqrstuvwxyz0123456789\r\n",
            ),
            &["hunter22".to_string(), "abc".to_string()],
        );
        let text = String::from_utf8_lossy(&frame).into_owned();
        assert!(!text.contains("hunter22"));
        assert!(!text.contains("ghp_abcdefghijklmnopqrstuvwxyz0123456789"));
        let decoded = decode_block(&frame).unwrap();
        let lines: Vec<String> = decoded
            .lines
            .iter()
            .map(|line| line.text().to_string())
            .collect();
        assert!(lines[0].starts_with("token is ********"), "{lines:?}");
        assert!(lines[0].ends_with("pin abc"), "{lines:?}");
        assert_eq!(decoded.info.command, "1/1 · echo ${RUSTLE_SECRET_token}");
    }
}
