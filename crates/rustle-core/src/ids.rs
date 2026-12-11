use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PaneId(pub u64);

impl fmt::Display for SessionId {
    /// Formats the id as `s<number>`.
    ///
    /// # Arguments
    /// * `f` - The formatter.
    ///
    /// # Errors
    /// Propagates formatter errors.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "s{}", self.0)
    }
}

impl fmt::Display for PaneId {
    /// Formats the id as `p<number>`.
    ///
    /// # Arguments
    /// * `f` - The formatter.
    ///
    /// # Errors
    /// Propagates formatter errors.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "p{}", self.0)
    }
}

#[derive(Debug, Default)]
pub struct IdAllocator {
    sessions: AtomicU64,
    panes: AtomicU64,
}

impl IdAllocator {
    /// Creates an allocator whose first ids are 1.
    ///
    /// # Returns
    /// A fresh allocator.
    pub const fn new() -> Self {
        Self {
            sessions: AtomicU64::new(0),
            panes: AtomicU64::new(0),
        }
    }

    /// Hands out the next session id.
    ///
    /// # Returns
    /// An id never returned before by this allocator.
    pub fn next_session(&self) -> SessionId {
        SessionId(self.sessions.fetch_add(1, Ordering::Relaxed) + 1)
    }

    /// Hands out the next pane id.
    ///
    /// # Returns
    /// An id never returned before by this allocator.
    pub fn next_pane(&self) -> PaneId {
        PaneId(self.panes.fetch_add(1, Ordering::Relaxed) + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_formatted() {
        let ids = IdAllocator::new();
        let first = ids.next_session();
        let second = ids.next_session();
        assert_ne!(first, second);
        assert_eq!(first.to_string(), "s1");
        assert_eq!(ids.next_pane().to_string(), "p1");
        assert_eq!(ids.next_pane(), PaneId(2));
    }
}
