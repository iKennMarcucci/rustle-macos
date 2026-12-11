use rustle_term::{Block, BlockKind, decode_block, encode_block};

use crate::record::{
    CommandRecord, DeleteReport, NewSession, PaneRecord, RestoredSession, SessionChange,
    SessionState, SessionSummary, SessionUid, StoreError, Usage, duration_millis, millis,
};
use crate::redact::Redactor;
use crate::retention::{Retention, plan};
use crate::store::SessionStore;
use crate::tree::{PaneKey, PaneTree};

const ENFORCE_STEP: u64 = 1024 * 1024;

pub struct Library<S> {
    store: S,
    redactor: Redactor,
    retention: Retention,
    unchecked: u64,
}

impl<S: SessionStore> Library<S> {
    /// Creates the session library over a store.
    ///
    /// # Arguments
    /// * `store` - Where sessions are kept.
    /// * `redactor` - Hides secrets before anything is written.
    /// * `retention` - The storage limits.
    ///
    /// # Returns
    /// The library.
    pub fn new(store: S, redactor: Redactor, retention: Retention) -> Self {
        Self {
            store,
            redactor,
            retention,
            unchecked: 0,
        }
    }

    /// Returns the underlying store.
    ///
    /// # Returns
    /// The store.
    pub fn store(&self) -> &S {
        &self.store
    }

    /// Repairs the store and applies the limits, as done once at startup.
    ///
    /// # Arguments
    /// * `now_ms` - The current time in Unix milliseconds.
    ///
    /// # Returns
    /// What the limits removed.
    ///
    /// # Errors
    /// Returns the storage failure.
    pub fn startup(&mut self, now_ms: i64) -> Result<DeleteReport, StoreError> {
        self.store.reconcile()?;
        self.enforce(now_ms)
    }

    /// Starts recording a session.
    ///
    /// # Arguments
    /// * `session` - Its id, title, layout and creation time.
    ///
    /// # Errors
    /// Returns the storage failure.
    pub fn open(&mut self, session: NewSession) -> Result<(), StoreError> {
        let session = NewSession {
            title: self.redactor.text(&session.title),
            ..session
        };
        self.store.create(&session)
    }

    /// Records a finished block of a session's pane.
    ///
    /// # Arguments
    /// * `uid` - The session.
    /// * `pane` - The pane that ran it.
    /// * `block` - The block; secrets are hidden in a copy before writing.
    /// * `branch` - The git branch of its folder, if any.
    /// * `now_ms` - The current time in Unix milliseconds.
    ///
    /// # Errors
    /// Returns the storage failure.
    pub fn record(
        &mut self,
        uid: &SessionUid,
        pane: PaneKey,
        block: &Block,
        branch: Option<&str>,
        now_ms: i64,
    ) -> Result<(), StoreError> {
        let mut block = block.clone();
        self.redactor.block(&mut block);
        let command = CommandRecord {
            pane,
            kind: block.info.kind,
            text: block.info.command.clone(),
            cwd: block.info.cwd.clone(),
            branch: branch.map(str::to_string),
            started_ms: millis(block.info.started),
            duration_ms: block.info.duration.map(duration_millis),
            exit: block.info.exit,
        };
        let bytes = encode_block(&block);
        let total = self.store.append(uid, &command, &bytes)?;
        self.store.change(uid, &SessionChange::LastActive(now_ms))?;
        if total > self.retention.max_session_bytes {
            self.store.trim(uid, self.retention.max_session_bytes)?;
        }
        self.unchecked += u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if self.unchecked >= ENFORCE_STEP {
            self.unchecked = 0;
            self.enforce(now_ms)?;
        }
        Ok(())
    }

    /// Updates a session's title as the shell or program sets it.
    ///
    /// # Arguments
    /// * `uid` - The session.
    /// * `title` - The new title; secrets are hidden.
    ///
    /// # Errors
    /// Returns the storage failure.
    pub fn set_title(&mut self, uid: &SessionUid, title: &str) -> Result<(), StoreError> {
        let title = self.redactor.text(title);
        self.store.change(uid, &SessionChange::Title(title))
    }

    /// Saves a session's pane layout.
    ///
    /// # Arguments
    /// * `uid` - The session.
    /// * `tree` - The pane tree.
    ///
    /// # Errors
    /// Returns the storage failure.
    pub fn set_layout(&mut self, uid: &SessionUid, tree: &PaneTree) -> Result<(), StoreError> {
        self.store
            .change(uid, &SessionChange::Layout(tree.to_layout()))
    }

    /// Saves where a pane's shell is and which shell it runs.
    ///
    /// # Arguments
    /// * `uid` - The session.
    /// * `pane` - The pane's key, folder and shell.
    ///
    /// # Errors
    /// Returns the storage failure.
    pub fn set_pane(&mut self, uid: &SessionUid, pane: PaneRecord) -> Result<(), StoreError> {
        self.store.change(uid, &SessionChange::Pane(pane))
    }

    /// Marks a session open again or closed.
    ///
    /// # Arguments
    /// * `uid` - The session.
    /// * `state` - Open or closed.
    /// * `now_ms` - The current time in Unix milliseconds.
    ///
    /// # Errors
    /// Returns the storage failure.
    pub fn set_state(
        &mut self,
        uid: &SessionUid,
        state: SessionState,
        now_ms: i64,
    ) -> Result<(), StoreError> {
        self.store.change(uid, &SessionChange::State(state))?;
        self.store.change(uid, &SessionChange::LastActive(now_ms))
    }

    /// Gives a session a name of the user's choice, or removes it.
    ///
    /// # Arguments
    /// * `uid` - The session.
    /// * `name` - The name; blank removes it.
    ///
    /// # Errors
    /// Returns the storage failure.
    pub fn rename(&mut self, uid: &SessionUid, name: Option<&str>) -> Result<(), StoreError> {
        let name = name
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(|name| self.redactor.text(name));
        self.store.change(uid, &SessionChange::CustomTitle(name))
    }

    /// Pins or unpins a session; pinned sessions are never removed by the limits.
    ///
    /// # Arguments
    /// * `uid` - The session.
    /// * `pinned` - The new state.
    ///
    /// # Errors
    /// Returns the storage failure.
    pub fn pin(&mut self, uid: &SessionUid, pinned: bool) -> Result<(), StoreError> {
        self.store.change(uid, &SessionChange::Pinned(pinned))
    }

    /// Deletes sessions with no residue.
    ///
    /// # Arguments
    /// * `uids` - The sessions.
    ///
    /// # Returns
    /// How many were deleted and the bytes freed.
    ///
    /// # Errors
    /// Returns the storage failure.
    pub fn delete(&mut self, uids: &[SessionUid]) -> Result<DeleteReport, StoreError> {
        self.store.delete(uids)
    }

    /// Deletes every closed session.
    ///
    /// # Returns
    /// How many were deleted and the bytes freed.
    ///
    /// # Errors
    /// Returns the storage failure.
    pub fn delete_history(&mut self) -> Result<DeleteReport, StoreError> {
        let closed: Vec<SessionUid> = self
            .store
            .sessions()?
            .into_iter()
            .filter(|session| session.state == SessionState::Closed)
            .map(|session| session.uid)
            .collect();
        self.store.delete(&closed)
    }

    /// Lists every stored session.
    ///
    /// # Returns
    /// Pinned first, then newest first.
    ///
    /// # Errors
    /// Returns the storage failure.
    pub fn list(&self) -> Result<Vec<SessionSummary>, StoreError> {
        self.store.sessions()
    }

    /// Finds sessions by name or command text.
    ///
    /// # Arguments
    /// * `query` - The text.
    ///
    /// # Returns
    /// The matching sessions.
    ///
    /// # Errors
    /// Returns the storage failure.
    pub fn search(&self, query: &str) -> Result<Vec<SessionUid>, StoreError> {
        self.store.search(query)
    }

    /// Reads a session back with its layout, blocks and command history.
    ///
    /// # Arguments
    /// * `uid` - The session.
    ///
    /// # Returns
    /// The session, or `None` when it does not exist; damaged blocks are skipped.
    ///
    /// # Errors
    /// Returns the storage failure.
    pub fn load(&self, uid: &SessionUid) -> Result<Option<RestoredSession>, StoreError> {
        let Some(stored) = self.store.load(uid)? else {
            return Ok(None);
        };
        let tree = PaneTree::from_layout(&stored.layout).unwrap_or_default();
        let mut blocks = Vec::new();
        let mut history = Vec::new();
        for (command, bytes) in &stored.commands {
            if command.kind == BlockKind::Command && !command.text.trim().is_empty() {
                history.push(command.text.clone());
            }
            if let Ok(block) = decode_block(bytes) {
                blocks.push((command.pane, block));
            }
        }
        Ok(Some(RestoredSession {
            summary: stored.summary,
            tree,
            panes: stored.panes,
            blocks,
            history,
        }))
    }

    /// Measures the space session data uses.
    ///
    /// # Returns
    /// Session count and total bytes.
    ///
    /// # Errors
    /// Returns the storage failure.
    pub fn usage(&self) -> Result<Usage, StoreError> {
        self.store.usage()
    }

    /// Applies the retention limits now.
    ///
    /// # Arguments
    /// * `now_ms` - The current time in Unix milliseconds.
    ///
    /// # Returns
    /// What was deleted; trimmed bytes are added to `bytes_freed`.
    ///
    /// # Errors
    /// Returns the storage failure.
    pub fn enforce(&mut self, now_ms: i64) -> Result<DeleteReport, StoreError> {
        let decision = plan(&self.store.sessions()?, &self.retention, now_ms);
        if decision.is_empty() {
            return Ok(DeleteReport::default());
        }
        let mut report = self.store.delete(&decision.delete)?;
        for uid in &decision.trim {
            report.bytes_freed += self.store.trim(uid, self.retention.max_session_bytes)?;
        }
        Ok(report)
    }
}
