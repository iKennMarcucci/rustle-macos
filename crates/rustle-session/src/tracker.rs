use crate::record::{NewSession, PaneRecord, SessionChange, SessionUid};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub title: String,
    pub layout: String,
    pub panes: Vec<PaneRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tracker {
    uid: SessionUid,
    sent: Snapshot,
}

impl Tracker {
    /// Starts following a recorded session from its first state.
    ///
    /// # Arguments
    /// * `uid` - The stored session's id.
    /// * `current` - The session as it is now.
    /// * `created_ms` - The creation time in Unix milliseconds.
    ///
    /// # Returns
    /// The tracker, which still owes the pane records, and the row to create.
    pub fn new(uid: SessionUid, current: &Snapshot, created_ms: i64) -> (Self, NewSession) {
        let session = NewSession {
            uid,
            title: current.title.clone(),
            layout: current.layout.clone(),
            created_ms,
        };
        let sent = Snapshot {
            panes: Vec::new(),
            ..current.clone()
        };
        (Self { uid, sent }, session)
    }

    /// Follows a stored session again, owing it the whole current state.
    ///
    /// # Arguments
    /// * `uid` - The stored session's id.
    ///
    /// # Returns
    /// The tracker; its first changes carry the title, the layout and every pane.
    pub fn resume(uid: SessionUid) -> Self {
        Self {
            uid,
            sent: Snapshot::default(),
        }
    }

    /// Returns the stored session's id.
    ///
    /// # Returns
    /// The id.
    pub fn uid(&self) -> SessionUid {
        self.uid
    }

    /// Compares the session with what was last stored.
    ///
    /// # Arguments
    /// * `current` - The session as it is now.
    ///
    /// # Returns
    /// The changes to store, in order: title, layout, then each new or moved pane.
    pub fn changes(&mut self, current: Snapshot) -> Vec<SessionChange> {
        let mut changes = Vec::new();
        if current.title != self.sent.title {
            changes.push(SessionChange::Title(current.title.clone()));
        }
        if current.layout != self.sent.layout {
            changes.push(SessionChange::Layout(current.layout.clone()));
        }
        changes.extend(
            current
                .panes
                .iter()
                .filter(|pane| !self.sent.panes.contains(pane))
                .cloned()
                .map(SessionChange::Pane),
        );
        self.sent = current;
        changes
    }
}
