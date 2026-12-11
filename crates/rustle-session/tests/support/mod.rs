#![allow(dead_code)]

use std::collections::BTreeMap;

use rustle_core::color::Rgba;
use rustle_core::shell::{MarkerKind, encode_marker};
use rustle_session::{
    CommandRecord, DeleteReport, NewSession, PaneRecord, SessionChange, SessionState, SessionStore,
    SessionSummary, SessionUid, StoreError, StoredSession, Usage,
};
use rustle_term::{Block, GridSize, Palette, Terminal};

const NONCE: &str = "ffeeddccbbaa99887766554433221100";

pub fn uid(seed: u8) -> SessionUid {
    SessionUid::from_bytes([seed; 16])
}

pub fn block(command: &str, output: &str) -> Block {
    let palette = Palette {
        ansi: [Rgba::from_hex(0x808080); 16],
        foreground: Rgba::from_hex(0xE8EAED),
        background: Rgba::from_hex(0x0A0C0F),
        cursor: Rgba::from_hex(0x1597C1),
        link: Rgba::from_hex(0x3DB6E0),
    };
    let size = GridSize {
        columns: 80,
        rows: 6,
        cell_width: 8,
        cell_height: 16,
    };
    let mut term = Terminal::new(size, palette, 1000);
    term.set_marker_nonce(NONCE);
    term.start_shell_blocks();
    let mut bytes = encode_marker(NONCE, MarkerKind::Ready, b"zsh");
    bytes.extend(encode_marker(NONCE, MarkerKind::State, b"/tmp"));
    bytes.extend(encode_marker(NONCE, MarkerKind::EditorReady, b""));
    bytes.extend(encode_marker(
        NONCE,
        MarkerKind::CommandStart,
        command.as_bytes(),
    ));
    term.feed(&bytes);
    term.feed(output.as_bytes());
    term.feed(&encode_marker(NONCE, MarkerKind::CommandEnd, b"0"));
    term.blocks().last().cloned().unwrap()
}

#[derive(Clone)]
pub struct Entry {
    pub summary: SessionSummary,
    pub layout: String,
    pub panes: Vec<PaneRecord>,
    pub commands: Vec<(CommandRecord, Vec<u8>)>,
}

#[derive(Default)]
pub struct MemoryStore {
    pub sessions: BTreeMap<SessionUid, Entry>,
    pub trims: Vec<(SessionUid, u64)>,
    pub reconciled: usize,
}

impl SessionStore for MemoryStore {
    fn create(&mut self, session: &NewSession) -> Result<(), StoreError> {
        self.sessions.insert(
            session.uid,
            Entry {
                summary: SessionSummary {
                    uid: session.uid,
                    title: session.title.clone(),
                    custom_title: None,
                    created_ms: session.created_ms,
                    last_active_ms: session.created_ms,
                    pinned: false,
                    state: SessionState::Open,
                    bytes: 0,
                    commands: 0,
                },
                layout: session.layout.clone(),
                panes: Vec::new(),
                commands: Vec::new(),
            },
        );
        Ok(())
    }

    fn change(&mut self, uid: &SessionUid, change: &SessionChange) -> Result<(), StoreError> {
        let entry = self
            .sessions
            .get_mut(uid)
            .ok_or(StoreError::UnknownSession)?;
        let summary = &mut entry.summary;
        match change.clone() {
            SessionChange::Title(title) => summary.title = title,
            SessionChange::CustomTitle(name) => summary.custom_title = name,
            SessionChange::Pinned(pinned) => summary.pinned = pinned,
            SessionChange::Layout(layout) => entry.layout = layout,
            SessionChange::State(state) => summary.state = state,
            SessionChange::LastActive(time) => summary.last_active_ms = time,
            SessionChange::Pane(pane) => {
                entry.panes.retain(|known| known.key != pane.key);
                entry.panes.push(pane);
            }
        }
        Ok(())
    }

    fn append(
        &mut self,
        uid: &SessionUid,
        command: &CommandRecord,
        block: &[u8],
    ) -> Result<u64, StoreError> {
        let entry = self
            .sessions
            .get_mut(uid)
            .ok_or(StoreError::UnknownSession)?;
        entry.commands.push((command.clone(), block.to_vec()));
        entry.summary.commands += 1;
        entry.summary.bytes += block.len() as u64;
        Ok(entry.summary.bytes)
    }

    fn sessions(&self) -> Result<Vec<SessionSummary>, StoreError> {
        let mut list: Vec<SessionSummary> = self
            .sessions
            .values()
            .map(|entry| entry.summary.clone())
            .collect();
        list.sort_by_key(|summary| (!summary.pinned, -summary.last_active_ms));
        Ok(list)
    }

    fn search(&self, query: &str) -> Result<Vec<SessionUid>, StoreError> {
        let query = query.to_ascii_lowercase();
        Ok(self
            .sessions()?
            .into_iter()
            .filter(|summary| {
                let entry = &self.sessions[&summary.uid];
                summary
                    .display_title()
                    .to_ascii_lowercase()
                    .contains(&query)
                    || entry
                        .commands
                        .iter()
                        .any(|(command, _)| command.text.to_ascii_lowercase().contains(&query))
            })
            .map(|summary| summary.uid)
            .collect())
    }

    fn load(&self, uid: &SessionUid) -> Result<Option<StoredSession>, StoreError> {
        Ok(self.sessions.get(uid).map(|entry| StoredSession {
            summary: entry.summary.clone(),
            layout: entry.layout.clone(),
            panes: entry.panes.clone(),
            commands: entry.commands.clone(),
        }))
    }

    fn delete(&mut self, uids: &[SessionUid]) -> Result<DeleteReport, StoreError> {
        let mut report = DeleteReport::default();
        for uid in uids {
            if let Some(entry) = self.sessions.remove(uid) {
                report.sessions += 1;
                report.bytes_freed += entry.summary.bytes;
            }
        }
        Ok(report)
    }

    fn trim(&mut self, uid: &SessionUid, max_bytes: u64) -> Result<u64, StoreError> {
        self.trims.push((*uid, max_bytes));
        let entry = self
            .sessions
            .get_mut(uid)
            .ok_or(StoreError::UnknownSession)?;
        let freed = entry.summary.bytes.saturating_sub(max_bytes);
        entry.summary.bytes -= freed;
        Ok(freed)
    }

    fn reconcile(&mut self) -> Result<(), StoreError> {
        self.reconciled += 1;
        for entry in self.sessions.values_mut() {
            entry.summary.state = SessionState::Closed;
        }
        Ok(())
    }

    fn usage(&self) -> Result<Usage, StoreError> {
        Ok(Usage {
            sessions: self.sessions.len(),
            total_bytes: self
                .sessions
                .values()
                .map(|entry| entry.summary.bytes)
                .sum(),
        })
    }
}
