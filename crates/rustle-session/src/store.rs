use crate::record::{
    CommandRecord, DeleteReport, NewSession, SessionChange, SessionSummary, SessionUid, StoreError,
    StoredSession, Usage,
};

pub trait SessionStore {
    /// Adds a session, open, with no panes or commands yet.
    ///
    /// # Arguments
    /// * `session` - Its id, title, layout and creation time.
    ///
    /// # Errors
    /// Returns the storage failure.
    fn create(&mut self, session: &NewSession) -> Result<(), StoreError>;

    /// Changes one field of a session.
    ///
    /// # Arguments
    /// * `uid` - The session.
    /// * `change` - The new value.
    ///
    /// # Errors
    /// `UnknownSession` when it does not exist, else the storage failure.
    fn change(&mut self, uid: &SessionUid, change: &SessionChange) -> Result<(), StoreError>;

    /// Appends a finished block and its command row.
    ///
    /// # Arguments
    /// * `uid` - The session.
    /// * `command` - The command row.
    /// * `block` - The encoded block.
    ///
    /// # Returns
    /// The session's stored bytes afterwards.
    ///
    /// # Errors
    /// `UnknownSession` when it does not exist, else the storage failure.
    fn append(
        &mut self,
        uid: &SessionUid,
        command: &CommandRecord,
        block: &[u8],
    ) -> Result<u64, StoreError>;

    /// Lists every stored session.
    ///
    /// # Returns
    /// Pinned first, then by last activity, newest first.
    ///
    /// # Errors
    /// Returns the storage failure.
    fn sessions(&self) -> Result<Vec<SessionSummary>, StoreError>;

    /// Finds sessions whose name or a command contains a text, ignoring ASCII case.
    ///
    /// # Arguments
    /// * `query` - The text.
    ///
    /// # Returns
    /// Matching sessions in list order.
    ///
    /// # Errors
    /// Returns the storage failure.
    fn search(&self, query: &str) -> Result<Vec<SessionUid>, StoreError>;

    /// Reads a session with its panes, commands and encoded blocks.
    ///
    /// # Arguments
    /// * `uid` - The session.
    ///
    /// # Returns
    /// The session, or `None` when it does not exist; unreadable blocks are left out.
    ///
    /// # Errors
    /// Returns the storage failure.
    fn load(&self, uid: &SessionUid) -> Result<Option<StoredSession>, StoreError>;

    /// Deletes sessions so that none of their data is left in Rustle's files.
    ///
    /// # Arguments
    /// * `uids` - The sessions; unknown ones are skipped.
    ///
    /// # Returns
    /// How many were deleted and the bytes freed.
    ///
    /// # Errors
    /// `Residue` when the check after deleting finds data left, else the storage failure.
    fn delete(&mut self, uids: &[SessionUid]) -> Result<DeleteReport, StoreError>;

    /// Drops a session's oldest output until it fits, keeping each pane's newest segment.
    ///
    /// # Arguments
    /// * `uid` - The session.
    /// * `max_bytes` - The size to get under.
    ///
    /// # Returns
    /// The bytes freed.
    ///
    /// # Errors
    /// Returns the storage failure.
    fn trim(&mut self, uid: &SessionUid, max_bytes: u64) -> Result<u64, StoreError>;

    /// Repairs the store after a crash: finishes deletions, drops orphans, closes stale sessions.
    ///
    /// # Errors
    /// Returns the storage failure.
    fn reconcile(&mut self) -> Result<(), StoreError>;

    /// Measures the space Rustle's session data uses.
    ///
    /// # Returns
    /// Session count and total bytes, index included.
    ///
    /// # Errors
    /// Returns the storage failure.
    fn usage(&self) -> Result<Usage, StoreError>;
}
