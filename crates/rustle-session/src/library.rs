use rustle_term::{Block, BlockKind, decode_block, encode_block};

use crate::record::{
    CommandRecord, DeleteReport, NewSession, RestoredSession, SessionChange, SessionState,
    SessionSummary, SessionUid, StoreError, Usage, duration_millis, millis,
};
use crate::redact::Redactor;
use crate::retention::{Retention, plan};
use crate::store::SessionStore;
use crate::tree::{PaneKey, PaneTree};

const ENFORCE_STEP: u64 = 1024 * 1024;
pub const RECORDED_LINES: usize = 10_000;
pub const RESTORED_LINES: usize = 20_000;

/// Copies a block for recording, keeping only its last lines.
///
/// # Arguments
/// * `block` - The finished block.
///
/// # Returns
/// The block with at most `RECORDED_LINES` output lines.
pub fn recordable(block: &Block) -> Block {
    let start = block.lines.len().saturating_sub(RECORDED_LINES);
    Block {
        info: block.info.clone(),
        lines: block.lines[start..].to_vec(),
    }
}

/// Hands each pane of a restored layout its stored blocks, newest output first to stay.
///
/// # Arguments
/// * `tree` - The restored layout; blocks of panes it lacks go to its first pane.
/// * `blocks` - The stored blocks with their pane, oldest first.
/// * `max_lines` - Output lines kept per pane; a pane's newest block always stays.
///
/// # Returns
/// Every pane of the layout in order, with its blocks oldest first.
pub fn pane_blocks(
    tree: &PaneTree,
    blocks: Vec<(PaneKey, Block)>,
    max_lines: usize,
) -> Vec<(PaneKey, Vec<Block>)> {
    let leaves = tree.leaves();
    let mut groups: Vec<(PaneKey, Vec<Block>)> =
        leaves.iter().map(|key| (*key, Vec::new())).collect();
    for (key, block) in blocks {
        let index = leaves.iter().position(|leaf| *leaf == key).unwrap_or(0);
        if let Some((_, group)) = groups.get_mut(index) {
            group.push(block);
        }
    }
    for (_, group) in &mut groups {
        let mut lines = 0;
        let keep = group
            .iter()
            .rev()
            .take_while(|block| {
                let size = block.lines.len().max(1);
                let fits = lines == 0 || lines + size <= max_lines;
                lines += size;
                fits
            })
            .count();
        group.drain(..group.len() - keep);
    }
    groups
}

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

    /// Returns the underlying store for changes that do not concern sessions.
    ///
    /// # Returns
    /// The store.
    pub fn store_mut(&mut self) -> &mut S {
        &mut self.store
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
        let empty = self.drop_empty()?;
        let limits = self.enforce(now_ms)?;
        Ok(DeleteReport {
            sessions: empty.sessions + limits.sessions,
            bytes_freed: empty.bytes_freed + limits.bytes_freed,
        })
    }

    /// Deletes closed sessions that ran no command and were neither named nor pinned.
    ///
    /// # Returns
    /// What was removed.
    ///
    /// # Errors
    /// Returns the storage failure.
    fn drop_empty(&mut self) -> Result<DeleteReport, StoreError> {
        let empty: Vec<SessionUid> = self
            .store
            .sessions()?
            .into_iter()
            .filter(|session| {
                session.state == SessionState::Closed
                    && session.commands == 0
                    && !session.pinned
                    && session.custom_title.is_none()
            })
            .map(|session| session.uid)
            .collect();
        if empty.is_empty() {
            return Ok(DeleteReport::default());
        }
        self.store.delete(&empty)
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
    /// * `block` - The block; only its last `RECORDED_LINES` lines are kept, with secrets hidden.
    /// * `branch` - The git branch of its folder, if any.
    /// * `now_ms` - The current time in Unix milliseconds.
    ///
    /// # Errors
    /// Returns the storage failure.
    pub fn record(
        &mut self,
        uid: &SessionUid,
        pane: PaneKey,
        mut block: Block,
        branch: Option<&str>,
        now_ms: i64,
    ) -> Result<(), StoreError> {
        let excess = block.lines.len().saturating_sub(RECORDED_LINES);
        block.lines.drain(..excess);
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

    /// Stores a change to a session, hiding secrets in titles.
    ///
    /// # Arguments
    /// * `uid` - The session.
    /// * `change` - The new title, name, layout, pane, state, pin or activity time.
    ///
    /// # Errors
    /// Returns the storage failure.
    pub fn update(&mut self, uid: &SessionUid, change: SessionChange) -> Result<(), StoreError> {
        let change = match change {
            SessionChange::Title(title) => SessionChange::Title(self.redactor.text(&title)),
            SessionChange::CustomTitle(name) => {
                SessionChange::CustomTitle(name.map(|name| self.redactor.text(&name)))
            }
            other => other,
        };
        self.store.change(uid, &change)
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
        self.store.change(uid, &SessionChange::LastActive(now_ms))?;
        if state == SessionState::Closed {
            self.drop_empty()?;
        }
        Ok(())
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
