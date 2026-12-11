use std::ops::DerefMut;
use std::sync::Arc;

use alacritty_terminal::sync::FairMutex;

use crate::terminal::Terminal;

#[derive(Clone)]
pub struct SharedTerminal(Arc<FairMutex<Terminal>>);

impl SharedTerminal {
    /// Wraps a terminal for use by the PTY reader thread and the UI.
    ///
    /// # Arguments
    /// * `terminal` - The terminal to share.
    ///
    /// # Returns
    /// A cloneable handle.
    pub fn new(terminal: Terminal) -> Self {
        Self(Arc::new(FairMutex::new(terminal)))
    }

    /// Locks the terminal; waiters are served in arrival order so neither side starves.
    ///
    /// # Returns
    /// A guard giving mutable access.
    pub fn lock(&self) -> impl DerefMut<Target = Terminal> + '_ {
        self.0.lock()
    }
}
