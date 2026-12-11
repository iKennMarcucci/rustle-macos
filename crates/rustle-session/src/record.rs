use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rustle_term::{Block, BlockKind};

use crate::tree::{PaneKey, PaneTree};

const UID_BYTES: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionUid([u8; UID_BYTES]);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Open,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSession {
    pub uid: SessionUid,
    pub title: String,
    pub layout: String,
    pub created_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    pub uid: SessionUid,
    pub title: String,
    pub custom_title: Option<String>,
    pub created_ms: i64,
    pub last_active_ms: i64,
    pub pinned: bool,
    pub state: SessionState,
    pub bytes: u64,
    pub commands: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneRecord {
    pub key: PaneKey,
    pub cwd: String,
    pub shell: String,
    pub suggestions: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandRecord {
    pub pane: PaneKey,
    pub kind: BlockKind,
    pub text: String,
    pub cwd: String,
    pub branch: Option<String>,
    pub started_ms: i64,
    pub duration_ms: Option<i64>,
    pub exit: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionChange {
    Title(String),
    CustomTitle(Option<String>),
    Pinned(bool),
    Layout(String),
    State(SessionState),
    LastActive(i64),
    Pane(PaneRecord),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSession {
    pub summary: SessionSummary,
    pub layout: String,
    pub panes: Vec<PaneRecord>,
    pub commands: Vec<(CommandRecord, Vec<u8>)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RestoredSession {
    pub summary: SessionSummary,
    pub tree: PaneTree,
    pub panes: Vec<PaneRecord>,
    pub blocks: Vec<(PaneKey, Block)>,
    pub history: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeleteReport {
    pub sessions: usize,
    pub bytes_freed: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub sessions: usize,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    Io(String),
    Database(String),
    Corrupt(String),
    Residue(String),
    UnknownSession,
}

impl SessionUid {
    /// Wraps 16 random bytes.
    ///
    /// # Arguments
    /// * `bytes` - Bytes from a secure random source.
    ///
    /// # Returns
    /// The id.
    pub fn from_bytes(bytes: [u8; UID_BYTES]) -> Self {
        Self(bytes)
    }

    /// Reads an id from its 32 lowercase hex characters.
    ///
    /// # Arguments
    /// * `text` - The hex form.
    ///
    /// # Returns
    /// The id, or `None` for any other text.
    pub fn parse(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        if bytes.len() != UID_BYTES * 2 {
            return None;
        }
        let mut out = [0u8; UID_BYTES];
        for (index, [high, low]) in bytes.as_chunks::<2>().0.iter().enumerate() {
            out[index] = (nibble(*high)? << 4) | nibble(*low)?;
        }
        Some(Self(out))
    }
}

/// Decodes one lowercase hex digit.
///
/// # Arguments
/// * `byte` - An ASCII byte.
///
/// # Returns
/// Its value, or `None` when it is not `0-9` or `a-f`.
fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

impl fmt::Display for SessionUid {
    /// Formats the id as 32 lowercase hex characters.
    ///
    /// # Arguments
    /// * `f` - The formatter.
    ///
    /// # Errors
    /// Propagates formatter errors.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl SessionSummary {
    /// Returns the name shown in lists.
    ///
    /// # Returns
    /// The user's name for the session, else its last title.
    pub fn display_title(&self) -> &str {
        self.custom_title.as_deref().unwrap_or(&self.title)
    }
}

impl fmt::Display for StoreError {
    /// Describes the failure.
    ///
    /// # Arguments
    /// * `f` - The formatter.
    ///
    /// # Errors
    /// Propagates formatter errors.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Io(message) => write!(f, "storage I/O failed: {message}"),
            StoreError::Database(message) => write!(f, "session index failed: {message}"),
            StoreError::Corrupt(message) => write!(f, "stored data is damaged: {message}"),
            StoreError::Residue(message) => write!(f, "deletion left data behind: {message}"),
            StoreError::UnknownSession => write!(f, "unknown session"),
        }
    }
}

impl std::error::Error for StoreError {}

/// Converts a wall-clock time to milliseconds since the Unix epoch.
///
/// # Arguments
/// * `time` - The time.
///
/// # Returns
/// Milliseconds, negative before 1970.
pub fn millis(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_millis()).unwrap_or(i64::MAX),
        Err(before) => -i64::try_from(before.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

/// Converts a duration to whole milliseconds.
///
/// # Arguments
/// * `duration` - The duration.
///
/// # Returns
/// Milliseconds, saturated.
pub fn duration_millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}
