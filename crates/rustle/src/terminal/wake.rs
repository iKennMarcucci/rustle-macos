use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::StreamExt;
use futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};

pub enum Wake {
    Output,
    Exited(i32),
}

#[derive(Clone)]
pub struct WakeSender {
    sender: UnboundedSender<Wake>,
    pending: Arc<AtomicBool>,
}

pub struct WakeReceiver {
    receiver: UnboundedReceiver<Wake>,
    pending: Arc<AtomicBool>,
}

/// Creates a channel that coalesces output notices until the receiver drains them.
///
/// # Returns
/// The sending and the receiving half.
pub fn channel() -> (WakeSender, WakeReceiver) {
    let (sender, receiver) = mpsc::unbounded();
    let pending = Arc::new(AtomicBool::new(false));
    (
        WakeSender {
            sender,
            pending: Arc::clone(&pending),
        },
        WakeReceiver { receiver, pending },
    )
}

impl WakeSender {
    /// Signals new output, sending a notice only when none is waiting.
    pub fn output(&self) {
        if !self.pending.swap(true, Ordering::AcqRel) {
            self.sender.unbounded_send(Wake::Output).ok();
        }
    }

    /// Signals that the shell exited.
    ///
    /// # Arguments
    /// * `code` - The shell's exit code.
    pub fn exited(&self, code: i32) {
        self.sender.unbounded_send(Wake::Exited(code)).ok();
    }
}

impl WakeReceiver {
    /// Waits for the next notice.
    ///
    /// # Returns
    /// The notice, or `None` once every sender is gone.
    pub async fn next(&mut self) -> Option<Wake> {
        self.receiver.next().await
    }

    /// Takes the waiting notices, then lets output signal again.
    ///
    /// # Arguments
    /// * `first` - The notice that woke the receiver.
    ///
    /// # Returns
    /// Every notice received so far, oldest first.
    pub fn drain(&mut self, first: Wake) -> Vec<Wake> {
        let mut wakes = vec![first];
        while let Ok(wake) = self.receiver.try_recv() {
            wakes.push(wake);
        }
        self.pending.swap(false, Ordering::AcqRel);
        wakes
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;
    use std::thread;
    use std::time::Duration;

    use futures::executor::block_on;

    use super::*;

    #[test]
    fn output_is_coalesced_until_drained() {
        let (sender, mut receiver) = channel();
        sender.output();
        sender.output();
        let first = block_on(receiver.next()).unwrap();
        assert_eq!(receiver.drain(first).len(), 1);
        sender.output();
        assert!(matches!(receiver.receiver.try_recv(), Ok(Wake::Output)));
    }

    #[test]
    fn the_last_output_always_wakes_the_receiver() {
        const ROUNDS: usize = 200_000;
        let (sender, mut receiver) = channel();
        let fed = Arc::new(AtomicUsize::new(0));
        let producer_fed = Arc::clone(&fed);
        let producer = thread::spawn(move || {
            for round in 1..=ROUNDS {
                producer_fed.store(round, Ordering::Release);
                sender.output();
            }
            sender
        });
        let (done, finished) = std::sync::mpsc::channel();
        thread::spawn(move || {
            while let Some(first) = block_on(receiver.next()) {
                receiver.drain(first);
                if fed.load(Ordering::Acquire) == ROUNDS {
                    done.send(()).ok();
                    return;
                }
            }
        });
        let _sender = producer.join().unwrap();
        assert!(finished.recv_timeout(Duration::from_secs(10)).is_ok());
    }
}
