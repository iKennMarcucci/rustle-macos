use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use futures::StreamExt;
use futures::channel::mpsc::{self, UnboundedReceiver};
use rustle_jobs::{MIN_MASKED_CHARS, StepRecord, StepState};
use rustle_session::{Redactor, recordable};
use rustle_term::{Block, BlockId, BlockInfo, BlockKind, FrozenLine, decode_block, encode_block};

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

/// Encodes a step attempt's block for the run log, with secrets hidden, within what the run may still store.
///
/// # Arguments
/// * `block` - The attempt's finished block.
/// * `secrets` - The run's secret values; those shorter than four characters are left alone.
/// * `allowance` - Bytes the run may still store.
/// * `notice` - The line put where output was dropped to fit.
///
/// # Returns
/// The whole block when it fits, else its last lines under the notice, else its header and the notice.
pub fn fit_frame(block: &Block, secrets: &[String], allowance: u64, notice: &str) -> Vec<u8> {
    let mut block = recordable(block);
    let literals = secrets
        .iter()
        .filter(|secret| secret.chars().count() >= MIN_MASKED_CHARS)
        .cloned()
        .collect();
    Redactor::new(literals).block(&mut block);
    let whole = encode_block(&block);
    if fits(&whole, allowance) {
        return whole;
    }
    let lines = std::mem::take(&mut block.lines);
    let cut = |keep: usize| {
        let mut lines_kept = Vec::with_capacity(keep + 1);
        lines_kept.push(FrozenLine::notice(notice));
        lines_kept.extend_from_slice(&lines[lines.len() - keep..]);
        encode_block(&Block {
            info: block.info.clone(),
            lines: lines_kept,
        })
    };
    let mut best = cut(0);
    let (mut low, mut high) = (0, lines.len());
    while low < high {
        let middle = (low + high).div_ceil(2);
        let frame = cut(middle);
        if fits(&frame, allowance) {
            best = frame;
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    best
}

/// Tells whether an encoded block fits in what a run may still store.
///
/// # Arguments
/// * `frame` - The encoded block.
/// * `allowance` - Bytes the run may still store.
///
/// # Returns
/// True when the frame is no larger than the allowance.
fn fits(frame: &[u8], allowance: u64) -> bool {
    u64::try_from(frame.len()).is_ok_and(|length| length <= allowance)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogTexts {
    pub missing: String,
    pub not_run: String,
}

/// Rebuilds the blocks of a stored run, one per step attempt.
///
/// # Arguments
/// * `steps` - The attempts with their encoded output, in order; an empty frame means none was kept.
/// * `texts` - The lines shown for a step that never ran and for output that is missing.
///
/// # Returns
/// The blocks, oldest first.
pub fn log_blocks(steps: &[(StepRecord, Vec<u8>)], texts: &LogTexts) -> Vec<Block> {
    steps
        .iter()
        .map(|(record, frame)| {
            if record.result.state == StepState::NotRun {
                return notice_block(record, &texts.not_run);
            }
            decode_block(frame)
                .ok()
                .filter(|_| !frame.is_empty())
                .unwrap_or_else(|| notice_block(record, &texts.missing))
        })
        .collect()
}

/// Builds the block of an attempt that has no stored output, from its record.
///
/// # Arguments
/// * `record` - The attempt.
/// * `notice` - The line the block shows.
///
/// # Returns
/// A block with the attempt's step, command, exit and times.
fn notice_block(record: &StepRecord, notice: &str) -> Block {
    let mut command = format!("{} · {}", record.result.step + 1, record.command);
    if record.result.attempt > 0 {
        command.push_str(&format!(" · retry {}", record.result.attempt));
    }
    let millis = |value: Option<i64>| value.and_then(|value| u64::try_from(value).ok());
    Block {
        info: BlockInfo {
            id: BlockId(0),
            kind: BlockKind::Process,
            command,
            cwd: String::new(),
            exit: record.result.exit,
            started: UNIX_EPOCH + Duration::from_millis(millis(record.started_ms).unwrap_or(0)),
            duration: millis(record.duration_ms).map(Duration::from_millis),
        },
        lines: vec![FrozenLine::notice(notice)],
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use futures::executor::block_on;
    use rustle_core::color::Rgba;
    use rustle_jobs::State;
    use rustle_term::{GridSize, Palette, Terminal, decode_block};

    use super::*;

    const NOTICE: &str = "earlier output was not kept";

    fn texts(block: &Block) -> Vec<String> {
        block
            .lines
            .iter()
            .map(|line| line.text().to_string())
            .collect()
    }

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
        let frame = fit_frame(
            &block(
                "token is hunter22 and pin abc\r\nkey ghp_abcdefghijklmnopqrstuvwxyz0123456789\r\n",
            ),
            &["hunter22".to_string(), "abc".to_string()],
            u64::MAX,
            NOTICE,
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

    #[test]
    fn output_over_the_allowance_keeps_its_last_lines_under_a_notice() {
        let output: String = (0..400)
            .map(|line| format!("line {line} secret hunter22 {}\r\n", "x".repeat(line % 37)))
            .collect();
        let step = block(&output);
        let secrets = ["hunter22".to_string()];
        let whole = fit_frame(&step, &secrets, u64::MAX, NOTICE);
        let allowance = u64::try_from(whole.len() / 3).unwrap();
        let frame = fit_frame(&step, &secrets, allowance, NOTICE);
        assert!(u64::try_from(frame.len()).unwrap() <= allowance);
        let decoded = decode_block(&frame).unwrap();
        let lines = texts(&decoded);
        assert_eq!(lines[0], NOTICE);
        assert!(lines.len() > 20 && lines.len() < 400, "{}", lines.len());
        assert!(
            lines
                .last()
                .unwrap()
                .starts_with("line 399 secret ********")
        );
        assert!(lines.iter().all(|line| !line.contains("hunter22")));
        let more = fit_frame(&step, &secrets, allowance + 512, NOTICE);
        assert!(decode_block(&more).unwrap().lines.len() >= decoded.lines.len());
        assert_eq!(decoded.info.command, step.info.command);
    }

    #[test]
    fn a_spent_run_keeps_only_the_header_and_the_notice() {
        let frame = fit_frame(&block("one\r\ntwo\r\n"), &[], 0, NOTICE);
        let decoded = decode_block(&frame).unwrap();
        assert_eq!(texts(&decoded), vec![NOTICE]);
        assert_eq!(decoded.info.exit, Some(0));
    }

    #[test]
    fn stored_steps_become_blocks_and_missing_output_reads_as_such() {
        let record = |step: usize, attempt: u8, exit: Option<i32>| StepRecord {
            result: rustle_jobs::StepResult {
                step,
                attempt,
                exit,
                state: if exit.is_some() {
                    StepState::Failed
                } else {
                    StepState::NotRun
                },
            },
            command: "make test".to_string(),
            started_ms: Some(1_700_000_000_000),
            duration_ms: Some(1500),
        };
        let kept = fit_frame(&block("done\r\n"), &[], u64::MAX, NOTICE);
        let blocks = log_blocks(
            &[
                (record(0, 0, Some(0)), kept),
                (record(1, 2, Some(2)), Vec::new()),
                (record(2, 0, None), vec![1, 2, 3]),
            ],
            &LogTexts {
                missing: "no output".to_string(),
                not_run: "did not run".to_string(),
            },
        );
        assert_eq!(blocks.len(), 3);
        assert_eq!(texts(&blocks[0]), vec!["done"]);
        assert_eq!(blocks[1].info.command, "2 · make test · retry 2");
        assert_eq!(blocks[1].info.exit, Some(2));
        assert_eq!(blocks[1].info.duration, Some(Duration::from_millis(1500)));
        assert_eq!(texts(&blocks[1]), vec!["no output"]);
        assert_eq!(blocks[2].info.command, "3 · make test");
        assert_eq!(blocks[2].info.exit, None);
        assert_eq!(texts(&blocks[2]), vec!["did not run"]);
    }
}
