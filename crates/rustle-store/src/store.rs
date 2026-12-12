use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use rustle_session::{
    CommandRecord, DeleteReport, NewSession, PaneKey, PaneRecord, SessionChange, SessionState,
    SessionStore, SessionSummary, SessionUid, StoreError, StoredSession, Usage,
};
use rustle_term::BlockKind;

use crate::fsutil::{remove_path, tree_size};
use crate::segment::{
    ROTATE_AT, append_frame, encode_frame, read_frame, segment_name, segment_number,
};
use crate::sqlite::{Connection, Row, SqlError, Value};

pub const INDEX_FILE: &str = "index.sqlite";
const SESSIONS_DIR: &str = "sessions";
pub(crate) const TRASH_DIR: &str = ".trash";
const PANES_DIR: &str = "panes";
const SCHEMA_VERSION: i64 = 3;
const OPEN: &str = "open";
const CLOSED: &str = "closed";
const DELETING: &str = "deleting";
const CONNECTION_PRAGMAS: &str = "PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON; PRAGMA journal_size_limit=1048576; PRAGMA synchronous=NORMAL;";
const LAYOUT_PRAGMAS: &str = "PRAGMA page_size=4096; PRAGMA auto_vacuum=INCREMENTAL;";
const SCHEMA: &str = "
CREATE TABLE sessions (
    id INTEGER PRIMARY KEY,
    uid TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL,
    custom_title TEXT,
    created INTEGER NOT NULL,
    last_active INTEGER NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0,
    state TEXT NOT NULL CHECK (state IN ('open', 'closed', 'deleting')),
    layout TEXT NOT NULL,
    bytes INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE panes (
    session_id INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    key INTEGER NOT NULL,
    cwd TEXT NOT NULL,
    shell TEXT NOT NULL,
    suggestions INTEGER NOT NULL DEFAULT 1,
    PRIMARY KEY (session_id, key)
);
CREATE TABLE commands (
    id INTEGER PRIMARY KEY,
    session_id INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    pane INTEGER NOT NULL,
    kind INTEGER NOT NULL,
    text TEXT NOT NULL,
    cwd TEXT NOT NULL,
    branch TEXT,
    started INTEGER NOT NULL,
    duration_ms INTEGER,
    exit INTEGER,
    segment INTEGER NOT NULL,
    offset INTEGER NOT NULL,
    length INTEGER NOT NULL
);
CREATE INDEX commands_session ON commands(session_id, id);
PRAGMA user_version = 2;
";
const MIGRATE_V2: &str = "
ALTER TABLE panes ADD COLUMN suggestions INTEGER NOT NULL DEFAULT 1;
PRAGMA user_version = 2;
";
const MIGRATE_V3: &str = "
CREATE TABLE jobs (
    id INTEGER PRIMARY KEY,
    uid TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    description TEXT NOT NULL,
    cwd TEXT NOT NULL,
    mode TEXT NOT NULL CHECK (mode IN ('visible', 'background')),
    schedule_kind TEXT NOT NULL CHECK (schedule_kind IN ('off', 'minutes', 'hours', 'days', 'cron')),
    schedule_value TEXT NOT NULL,
    schedule_anchor INTEGER,
    created INTEGER NOT NULL,
    updated INTEGER NOT NULL,
    state TEXT NOT NULL DEFAULT 'live' CHECK (state IN ('live', 'deleting'))
);
CREATE TABLE job_steps (
    job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    command TEXT NOT NULL,
    policy TEXT NOT NULL CHECK (policy IN ('stop', 'continue', 'retry')),
    retries INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (job_id, position)
);
CREATE TABLE job_variables (
    job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    name TEXT NOT NULL,
    default_value TEXT,
    secret INTEGER NOT NULL DEFAULT 0,
    last_value TEXT,
    PRIMARY KEY (job_id, name)
);
CREATE TABLE job_env (
    job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    name TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY (job_id, position)
);
CREATE TABLE job_runs (
    id INTEGER PRIMARY KEY,
    uid TEXT NOT NULL UNIQUE,
    job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    trigger TEXT NOT NULL CHECK (trigger IN ('manual', 'scheduled')),
    state TEXT NOT NULL CHECK (state IN ('running', 'finished', 'interrupted', 'skipped', 'deleting')),
    outcome TEXT,
    step INTEGER,
    reason TEXT,
    skipped INTEGER NOT NULL DEFAULT 0,
    started INTEGER NOT NULL,
    finished INTEGER,
    bytes INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX job_runs_job ON job_runs(job_id, started);
CREATE TABLE job_run_steps (
    run_id INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    step INTEGER NOT NULL,
    attempt INTEGER NOT NULL,
    command TEXT NOT NULL,
    exit INTEGER,
    state TEXT NOT NULL CHECK (state IN ('ok', 'failed', 'stopped', 'not_run')),
    started INTEGER,
    duration INTEGER,
    segment INTEGER,
    offset INTEGER,
    length INTEGER,
    PRIMARY KEY (run_id, seq)
);
CREATE TABLE meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
PRAGMA user_version = 3;
";
const SUMMARY_COLUMNS: &str = "s.uid, s.title, s.custom_title, s.created, s.last_active, s.pinned, s.state, s.bytes, (SELECT COUNT(*) FROM commands c WHERE c.session_id = s.id)";
const LIST_ORDER: &str = "ORDER BY s.pinned DESC, s.last_active DESC, s.id DESC";

#[derive(Default)]
struct Cursor {
    next: u32,
    panes: HashMap<u32, (u32, u64)>,
}

pub struct SqliteStore {
    pub(crate) connection: Connection,
    pub(crate) root: PathBuf,
    cursors: RefCell<HashMap<SessionUid, Cursor>>,
    pub(crate) run_cursors: RefCell<HashMap<rustle_jobs::RunUid, (u32, u64)>>,
}

/// Converts a database error.
///
/// # Arguments
/// * `error` - SQLite's error.
///
/// # Returns
/// The store error.
pub(crate) fn db(error: SqlError) -> StoreError {
    StoreError::Database(error.0)
}

/// Converts an I/O error.
///
/// # Arguments
/// * `error` - The I/O error.
///
/// # Returns
/// The store error.
pub(crate) fn io_error(error: io::Error) -> StoreError {
    StoreError::Io(error.to_string())
}

/// Creates a folder and its missing parents, readable only by the user.
///
/// # Arguments
/// * `path` - The folder.
///
/// # Errors
/// Returns the I/O error.
pub(crate) fn private_dir(path: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

/// Maps a block kind to its stored number.
///
/// # Arguments
/// * `kind` - The kind.
///
/// # Returns
/// 0 command, 1 background, 2 process.
fn kind_code(kind: BlockKind) -> i64 {
    match kind {
        BlockKind::Command => 0,
        BlockKind::Background => 1,
        BlockKind::Process => 2,
    }
}

/// Maps a stored number back to a block kind.
///
/// # Arguments
/// * `code` - The stored number.
///
/// # Returns
/// The kind; unknown numbers read as commands.
fn kind_of(code: i64) -> BlockKind {
    match code {
        1 => BlockKind::Background,
        2 => BlockKind::Process,
        _ => BlockKind::Command,
    }
}

/// Escapes `LIKE` wildcards so the query matches literally.
///
/// # Arguments
/// * `query` - The user's text.
///
/// # Returns
/// `%text%` with `%`, `_` and `\` escaped by `\`.
fn like_pattern(query: &str) -> String {
    let mut pattern = String::with_capacity(query.len() + 2);
    pattern.push('%');
    for ch in query.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            pattern.push('\\');
        }
        pattern.push(ch);
    }
    pattern.push('%');
    pattern
}

/// Reads a session summary from a row selected with `SUMMARY_COLUMNS`.
///
/// # Arguments
/// * `row` - The row.
///
/// # Returns
/// The summary, or `None` when the id is malformed.
fn summary(row: &Row<'_>) -> Option<SessionSummary> {
    Some(SessionSummary {
        uid: SessionUid::parse(&row.text(0))?,
        title: row.text(1),
        custom_title: row.opt_text(2),
        created_ms: row.int(3),
        last_active_ms: row.int(4),
        pinned: row.int(5) != 0,
        state: if row.text(6) == OPEN {
            SessionState::Open
        } else {
            SessionState::Closed
        },
        bytes: u64::try_from(row.int(7)).unwrap_or(0),
        commands: u64::try_from(row.int(8)).unwrap_or(0),
    })
}

impl SqliteStore {
    /// Opens the session store under the state root, creating it owner-only on first use.
    ///
    /// # Arguments
    /// * `root` - The state root.
    ///
    /// # Returns
    /// The store, with per-connection pragmas applied and the schema in place.
    ///
    /// # Errors
    /// Returns the storage failure, or `Database` for a schema newer than this build.
    pub fn open(root: &Path) -> Result<Self, StoreError> {
        private_dir(root).map_err(io_error)?;
        private_dir(&root.join(SESSIONS_DIR)).map_err(io_error)?;
        private_dir(&root.join(TRASH_DIR)).map_err(io_error)?;
        let index = root.join(INDEX_FILE);
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&index)
            .map_err(io_error)?;
        let connection = Connection::open(&index).map_err(db)?;
        connection.batch(CONNECTION_PRAGMAS).map_err(db)?;
        match connection
            .query_int("PRAGMA user_version", &[])
            .map_err(db)?
        {
            Some(0) | None => {
                connection.batch(LAYOUT_PRAGMAS).map_err(db)?;
                connection
                    .query("PRAGMA journal_mode=WAL", &[], |row| row.text(0))
                    .map_err(db)?;
                connection
                    .transaction(|| {
                        connection.batch(SCHEMA)?;
                        connection.batch(MIGRATE_V3)
                    })
                    .map_err(db)?;
            }
            Some(1) => {
                connection
                    .transaction(|| {
                        connection.batch(MIGRATE_V2)?;
                        connection.batch(MIGRATE_V3)
                    })
                    .map_err(db)?;
            }
            Some(2) => {
                connection
                    .transaction(|| connection.batch(MIGRATE_V3))
                    .map_err(db)?;
            }
            Some(SCHEMA_VERSION) => {}
            Some(other) => {
                return Err(StoreError::Database(format!(
                    "session index version {other} is newer than this Rustle"
                )));
            }
        }
        Ok(Self {
            connection,
            root: root.to_path_buf(),
            cursors: RefCell::new(HashMap::new()),
            run_cursors: RefCell::new(HashMap::new()),
        })
    }

    /// Returns a session's folder.
    ///
    /// # Arguments
    /// * `uid` - The session.
    ///
    /// # Returns
    /// `<root>/sessions/<uid>`.
    pub fn session_dir(&self, uid: &SessionUid) -> PathBuf {
        self.root.join(SESSIONS_DIR).join(uid.to_string())
    }

    /// Returns where a deleted session's folder waits for removal.
    ///
    /// # Arguments
    /// * `uid` - The session.
    ///
    /// # Returns
    /// `<root>/.trash/<uid>`.
    fn trash_dir(&self, uid: &SessionUid) -> PathBuf {
        self.root.join(TRASH_DIR).join(uid.to_string())
    }

    /// Returns a segment file's path.
    ///
    /// # Arguments
    /// * `uid` - The session.
    /// * `pane` - The pane key.
    /// * `segment` - The segment number.
    ///
    /// # Returns
    /// `<session>/panes/<pane>/seg-NNNNNN.bin`.
    fn segment_path(&self, uid: &SessionUid, pane: u32, segment: u32) -> PathBuf {
        self.session_dir(uid)
            .join(PANES_DIR)
            .join(pane.to_string())
            .join(segment_name(segment))
    }

    /// Lists a session's segment files.
    ///
    /// # Arguments
    /// * `uid` - The session.
    ///
    /// # Returns
    /// Pane key, segment number and size of each file.
    fn segments(&self, uid: &SessionUid) -> Vec<(u32, u32, u64)> {
        let mut found = Vec::new();
        let Ok(panes) = fs::read_dir(self.session_dir(uid).join(PANES_DIR)) else {
            return found;
        };
        for pane in panes.flatten() {
            let Some(key) = pane.file_name().to_str().and_then(|name| name.parse().ok()) else {
                continue;
            };
            let Ok(files) = fs::read_dir(pane.path()) else {
                continue;
            };
            for file in files.flatten() {
                let number = file.file_name().to_str().and_then(segment_number);
                if let (Some(number), Ok(meta)) = (number, file.metadata()) {
                    found.push((key, number, meta.len()));
                }
            }
        }
        found.sort_unstable();
        found
    }

    /// Picks the segment a pane's next frame goes to, rotating at 1 MB.
    ///
    /// # Arguments
    /// * `uid` - The session.
    /// * `pane` - The pane key.
    /// * `frame` - The frame size.
    ///
    /// # Returns
    /// The segment number.
    fn segment_for(&self, uid: &SessionUid, pane: u32, frame: u64) -> u32 {
        let mut cursors = self.cursors.borrow_mut();
        let cursor = cursors.entry(*uid).or_insert_with(|| {
            let mut cursor = Cursor::default();
            for (key, number, size) in self.segments(uid) {
                cursor.next = cursor.next.max(number + 1);
                cursor.panes.insert(key, (number, size));
            }
            cursor.next = cursor.next.max(1);
            cursor
        });
        match cursor.panes.get(&pane) {
            Some((number, size)) if *size == 0 || size + frame <= ROTATE_AT => *number,
            _ => {
                let number = cursor.next;
                cursor.next += 1;
                cursor.panes.insert(pane, (number, 0));
                number
            }
        }
    }

    /// Records bytes added to a pane's current segment.
    ///
    /// # Arguments
    /// * `uid` - The session.
    /// * `pane` - The pane key.
    /// * `added` - Bytes written.
    fn grow(&self, uid: &SessionUid, pane: u32, added: u64) {
        if let Some((_, size)) = self
            .cursors
            .borrow_mut()
            .get_mut(uid)
            .and_then(|cursor| cursor.panes.get_mut(&pane))
        {
            *size += added;
        }
    }

    /// Finds a session's row id.
    ///
    /// # Arguments
    /// * `uid` - The session.
    ///
    /// # Returns
    /// The id of a session that is not being deleted.
    ///
    /// # Errors
    /// `UnknownSession` when there is none.
    fn row_id(&self, uid: &SessionUid) -> Result<i64, StoreError> {
        let text = uid.to_string();
        self.connection
            .query_int(
                "SELECT id FROM sessions WHERE uid = ?1 AND state != 'deleting'",
                &[Value::Text(&text)],
            )
            .map_err(db)?
            .ok_or(StoreError::UnknownSession)
    }

    /// Returns the sizes of the index files.
    ///
    /// # Returns
    /// The database, WAL and shared-memory file sizes added up.
    pub(crate) fn index_bytes(&self) -> u64 {
        ["", "-wal", "-shm"]
            .iter()
            .map(|suffix| {
                fs::metadata(self.root.join(format!("{INDEX_FILE}{suffix}")))
                    .map_or(0, |meta| meta.len())
            })
            .sum()
    }

    /// Returns the size of the write-ahead log.
    ///
    /// # Returns
    /// Its size in bytes, 0 when absent.
    pub fn wal_bytes(&self) -> u64 {
        fs::metadata(self.root.join(format!("{INDEX_FILE}-wal"))).map_or(0, |meta| meta.len())
    }

    /// Counts free pages left in the database file.
    ///
    /// # Returns
    /// `PRAGMA freelist_count`.
    ///
    /// # Errors
    /// Returns the database failure.
    pub fn freelist(&self) -> Result<i64, StoreError> {
        Ok(self
            .connection
            .query_int("PRAGMA freelist_count", &[])
            .map_err(db)?
            .unwrap_or(0))
    }

    /// Gives freed pages back to the file system and empties the write-ahead log.
    ///
    /// # Errors
    /// Returns the database failure.
    pub(crate) fn compact(&self) -> Result<(), StoreError> {
        self.connection
            .query("PRAGMA incremental_vacuum", &[], |_| ())
            .map_err(db)?;
        let busy = self
            .connection
            .query("PRAGMA wal_checkpoint(TRUNCATE)", &[], |row| row.int(0))
            .map_err(db)?;
        if busy.first().copied().unwrap_or(0) != 0 {
            return Err(StoreError::Residue("the index is busy".to_string()));
        }
        Ok(())
    }

    /// Moves a session's folder to the trash, replacing an older copy there.
    ///
    /// # Arguments
    /// * `uid` - The session.
    ///
    /// # Errors
    /// Returns the I/O error.
    fn to_trash(&self, uid: &SessionUid) -> Result<(), StoreError> {
        let folder = self.session_dir(uid);
        if !folder.exists() {
            return Ok(());
        }
        let trash = self.trash_dir(uid);
        if fs::symlink_metadata(&trash).is_ok() {
            remove_path(&trash).map_err(io_error)?;
        }
        fs::rename(&folder, &trash).map_err(io_error)
    }

    /// Removes everything in the trash.
    ///
    /// # Returns
    /// The bytes removed.
    ///
    /// # Errors
    /// Returns the I/O error.
    pub(crate) fn empty_trash(&self) -> Result<u64, StoreError> {
        let trash = self.root.join(TRASH_DIR);
        let mut freed = 0;
        for entry in fs::read_dir(&trash).map_err(io_error)?.flatten() {
            let path = entry.path();
            freed += tree_size(&path);
            remove_path(&path).map_err(io_error)?;
        }
        Ok(freed)
    }

    /// Deletes sessions by row id following the delete protocol, then checks for residue.
    ///
    /// # Arguments
    /// * `targets` - Row ids and session ids.
    ///
    /// # Returns
    /// The bytes freed.
    ///
    /// # Errors
    /// `Residue` when a folder, row, free page or WAL byte is left, else the storage failure.
    fn remove(&self, targets: &[(i64, SessionUid)]) -> Result<u64, StoreError> {
        if targets.is_empty() {
            return Ok(0);
        }
        let before = self.index_bytes();
        self.connection.transaction(|| {
            for (id, _) in targets {
                self.connection
                    .execute(
                        "UPDATE sessions SET state = 'deleting' WHERE id = ?1",
                        &[Value::Int(*id)],
                    )
                    .map_err(db)?;
            }
            Ok::<_, StoreError>(())
        })?;
        for (_, uid) in targets {
            self.cursors.borrow_mut().remove(uid);
            self.to_trash(uid)?;
        }
        self.connection.transaction(|| {
            for (id, _) in targets {
                self.connection
                    .execute("DELETE FROM sessions WHERE id = ?1", &[Value::Int(*id)])
                    .map_err(db)?;
            }
            Ok::<_, StoreError>(())
        })?;
        self.compact()?;
        let freed = self.empty_trash()?;
        self.verify(targets)?;
        Ok(freed + before.saturating_sub(self.index_bytes()))
    }

    /// Checks that deleted sessions left nothing behind.
    ///
    /// # Arguments
    /// * `targets` - Row ids and session ids that were deleted.
    ///
    /// # Errors
    /// `Residue` naming what was found.
    fn verify(&self, targets: &[(i64, SessionUid)]) -> Result<(), StoreError> {
        for (id, uid) in targets {
            if self.session_dir(uid).exists() || self.trash_dir(uid).exists() {
                return Err(StoreError::Residue(format!("folder of {uid}")));
            }
            let rows = self
                .connection
                .query_int(
                    "SELECT (SELECT COUNT(*) FROM sessions WHERE id = ?1) + (SELECT COUNT(*) FROM panes WHERE session_id = ?1) + (SELECT COUNT(*) FROM commands WHERE session_id = ?1)",
                    &[Value::Int(*id)],
                )
                .map_err(db)?
                .unwrap_or(0);
            if rows != 0 {
                return Err(StoreError::Residue(format!("rows of {uid}")));
            }
        }
        let free = self.freelist()?;
        if free != 0 {
            return Err(StoreError::Residue(format!("{free} free pages")));
        }
        let wal = self.wal_bytes();
        if wal != 0 {
            return Err(StoreError::Residue(format!("{wal} WAL bytes")));
        }
        Ok(())
    }

    /// Lists every session row with its state, including ones being deleted.
    ///
    /// # Returns
    /// Row id, session id and state.
    ///
    /// # Errors
    /// Returns the database failure.
    fn all_rows(&self) -> Result<Vec<(i64, Option<SessionUid>, String)>, StoreError> {
        self.connection
            .query("SELECT id, uid, state FROM sessions", &[], |row| {
                (row.int(0), SessionUid::parse(&row.text(1)), row.text(2))
            })
            .map_err(db)
    }
}

impl SessionStore for SqliteStore {
    fn create(&mut self, session: &NewSession) -> Result<(), StoreError> {
        let uid = session.uid.to_string();
        self.connection
            .execute(
                "INSERT INTO sessions (uid, title, created, last_active, state, layout) VALUES (?1, ?2, ?3, ?3, 'open', ?4)",
                &[
                    Value::Text(&uid),
                    Value::Text(&session.title),
                    Value::Int(session.created_ms),
                    Value::Text(&session.layout),
                ],
            )
            .map_err(db)?;
        Ok(())
    }

    fn change(&mut self, uid: &SessionUid, change: &SessionChange) -> Result<(), StoreError> {
        let id = self.row_id(uid)?;
        let id = Value::Int(id);
        let (sql, value) = match change {
            SessionChange::Title(title) => (
                "UPDATE sessions SET title = ?2 WHERE id = ?1",
                Value::Text(title),
            ),
            SessionChange::CustomTitle(name) => (
                "UPDATE sessions SET custom_title = ?2 WHERE id = ?1",
                Value::from(name.as_deref()),
            ),
            SessionChange::Pinned(pinned) => (
                "UPDATE sessions SET pinned = ?2 WHERE id = ?1",
                Value::Int(i64::from(*pinned)),
            ),
            SessionChange::Layout(layout) => (
                "UPDATE sessions SET layout = ?2 WHERE id = ?1",
                Value::Text(layout),
            ),
            SessionChange::State(state) => (
                "UPDATE sessions SET state = ?2 WHERE id = ?1",
                Value::Text(match state {
                    SessionState::Open => OPEN,
                    SessionState::Closed => CLOSED,
                }),
            ),
            SessionChange::LastActive(time) => (
                "UPDATE sessions SET last_active = ?2 WHERE id = ?1",
                Value::Int(*time),
            ),
            SessionChange::Pane(pane) => {
                self.connection
                    .execute(
                        "INSERT OR REPLACE INTO panes (session_id, key, cwd, shell, suggestions) VALUES (?1, ?2, ?3, ?4, ?5)",
                        &[
                            id,
                            Value::Int(i64::from(pane.key.0)),
                            Value::Text(&pane.cwd),
                            Value::Text(&pane.shell),
                            Value::Int(i64::from(pane.suggestions)),
                        ],
                    )
                    .map_err(db)?;
                return Ok(());
            }
        };
        self.connection.execute(sql, &[id, value]).map_err(db)?;
        Ok(())
    }

    fn append(
        &mut self,
        uid: &SessionUid,
        command: &CommandRecord,
        block: &[u8],
    ) -> Result<u64, StoreError> {
        let id = self.row_id(uid)?;
        let frame = encode_frame(block);
        let pane = command.pane.0;
        let segment = self.segment_for(uid, pane, frame.len() as u64);
        let path = self.segment_path(uid, pane, segment);
        if let Some(folder) = path.parent() {
            private_dir(folder).map_err(io_error)?;
        }
        let (offset, added) = append_frame(&path, &frame).map_err(io_error)?;
        self.grow(uid, pane, added);
        let bytes = self.connection.transaction(|| {
            self.connection
                .execute(
                    "INSERT INTO commands (session_id, pane, kind, text, cwd, branch, started, duration_ms, exit, segment, offset, length) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                    &[
                        Value::Int(id),
                        Value::Int(i64::from(pane)),
                        Value::Int(kind_code(command.kind)),
                        Value::Text(&command.text),
                        Value::Text(&command.cwd),
                        Value::from(command.branch.as_deref()),
                        Value::Int(command.started_ms),
                        Value::from(command.duration_ms),
                        Value::from(command.exit.map(i64::from)),
                        Value::Int(i64::from(segment)),
                        Value::Int(i64::try_from(offset).unwrap_or(i64::MAX)),
                        Value::Int(i64::try_from(frame.len()).unwrap_or(i64::MAX)),
                    ],
                )
                .map_err(db)?;
            self.connection
                .execute(
                    "UPDATE sessions SET bytes = bytes + ?2 WHERE id = ?1",
                    &[Value::Int(id), Value::Int(i64::try_from(added).unwrap_or(0))],
                )
                .map_err(db)?;
            self.connection
                .query_int("SELECT bytes FROM sessions WHERE id = ?1", &[Value::Int(id)])
                .map_err(db)
        })?;
        Ok(bytes
            .and_then(|bytes| u64::try_from(bytes).ok())
            .unwrap_or(0))
    }

    fn sessions(&self) -> Result<Vec<SessionSummary>, StoreError> {
        Ok(self
            .connection
            .query(
                &format!("SELECT {SUMMARY_COLUMNS} FROM sessions s WHERE s.state != 'deleting' {LIST_ORDER}"),
                &[],
                summary,
            )
            .map_err(db)?
            .into_iter()
            .flatten()
            .collect())
    }

    fn search(&self, query: &str) -> Result<Vec<SessionUid>, StoreError> {
        let pattern = like_pattern(query);
        Ok(self
            .connection
            .query(
                &format!(
                    "SELECT s.uid FROM sessions s WHERE s.state != 'deleting' AND (s.title LIKE ?1 ESCAPE '\\' OR s.custom_title LIKE ?1 ESCAPE '\\' OR EXISTS (SELECT 1 FROM commands c WHERE c.session_id = s.id AND c.text LIKE ?1 ESCAPE '\\')) {LIST_ORDER}"
                ),
                &[Value::Text(&pattern)],
                |row| SessionUid::parse(&row.text(0)),
            )
            .map_err(db)?
            .into_iter()
            .flatten()
            .collect())
    }

    fn load(&self, uid: &SessionUid) -> Result<Option<StoredSession>, StoreError> {
        let text = uid.to_string();
        let found = self
            .connection
            .query(
                &format!("SELECT {SUMMARY_COLUMNS}, s.layout, s.id FROM sessions s WHERE s.uid = ?1 AND s.state != 'deleting'"),
                &[Value::Text(&text)],
                |row| (summary(row), row.text(9), row.int(10)),
            )
            .map_err(db)?
            .into_iter()
            .next();
        let Some((Some(summary), layout, id)) = found else {
            return Ok(None);
        };
        let panes = self
            .connection
            .query(
                "SELECT key, cwd, shell, suggestions FROM panes WHERE session_id = ?1 ORDER BY key",
                &[Value::Int(id)],
                |row| PaneRecord {
                    key: PaneKey(u32::try_from(row.int(0)).unwrap_or(0)),
                    cwd: row.text(1),
                    shell: row.text(2),
                    suggestions: row.int(3) != 0,
                },
            )
            .map_err(db)?;
        let rows = self
            .connection
            .query(
                "SELECT pane, kind, text, cwd, branch, started, duration_ms, exit, segment, offset, length FROM commands WHERE session_id = ?1 ORDER BY id",
                &[Value::Int(id)],
                |row| {
                    let pane = u32::try_from(row.int(0)).unwrap_or(0);
                    let command = CommandRecord {
                        pane: PaneKey(pane),
                        kind: kind_of(row.int(1)),
                        text: row.text(2),
                        cwd: row.text(3),
                        branch: row.opt_text(4),
                        started_ms: row.int(5),
                        duration_ms: row.opt_int(6),
                        exit: row.opt_int(7).and_then(|code| i32::try_from(code).ok()),
                    };
                    let place = (
                        u32::try_from(row.int(8)).unwrap_or(0),
                        u64::try_from(row.int(9)).unwrap_or(0),
                        u64::try_from(row.int(10)).unwrap_or(0),
                    );
                    (command, place)
                },
            )
            .map_err(db)?;
        let commands = rows
            .into_iter()
            .filter_map(|(command, (segment, offset, length))| {
                let path = self.segment_path(uid, command.pane.0, segment);
                read_frame(&path, offset, length).map(|bytes| (command, bytes))
            })
            .collect();
        Ok(Some(StoredSession {
            summary,
            layout,
            panes,
            commands,
        }))
    }

    fn delete(&mut self, uids: &[SessionUid]) -> Result<DeleteReport, StoreError> {
        let mut targets = Vec::new();
        for uid in uids.iter().collect::<BTreeSet<_>>() {
            match self.row_id(uid) {
                Ok(id) => targets.push((id, *uid)),
                Err(StoreError::UnknownSession) => {}
                Err(error) => return Err(error),
            }
        }
        let bytes_freed = self.remove(&targets)?;
        Ok(DeleteReport {
            sessions: targets.len(),
            bytes_freed,
        })
    }

    fn trim(&mut self, uid: &SessionUid, max_bytes: u64) -> Result<u64, StoreError> {
        let id = self.row_id(uid)?;
        let segments = self.segments(uid);
        let mut total: u64 = segments.iter().map(|(_, _, size)| size).sum();
        if total <= max_bytes {
            return Ok(0);
        }
        let mut newest: HashMap<u32, u32> = HashMap::new();
        for (pane, number, _) in &segments {
            let entry = newest.entry(*pane).or_insert(*number);
            *entry = (*entry).max(*number);
        }
        let mut oldest: Vec<(u32, u32, u64)> = segments
            .into_iter()
            .filter(|(pane, number, _)| newest.get(pane) != Some(number))
            .collect();
        oldest.sort_by_key(|(_, number, _)| *number);
        let mut freed = 0;
        for (pane, number, size) in oldest {
            if total <= max_bytes {
                break;
            }
            self.connection
                .execute(
                    "DELETE FROM commands WHERE session_id = ?1 AND pane = ?2 AND segment = ?3",
                    &[
                        Value::Int(id),
                        Value::Int(i64::from(pane)),
                        Value::Int(i64::from(number)),
                    ],
                )
                .map_err(db)?;
            fs::remove_file(self.segment_path(uid, pane, number)).map_err(io_error)?;
            total -= size;
            freed += size;
        }
        self.connection
            .execute(
                "UPDATE sessions SET bytes = ?2 WHERE id = ?1",
                &[
                    Value::Int(id),
                    Value::Int(i64::try_from(total).unwrap_or(0)),
                ],
            )
            .map_err(db)?;
        self.compact()?;
        Ok(freed)
    }

    fn reconcile(&mut self) -> Result<(), StoreError> {
        self.cursors.borrow_mut().clear();
        let rows = self.all_rows()?;
        let deleting: Vec<(i64, SessionUid)> = rows
            .iter()
            .filter(|(_, _, state)| state == DELETING)
            .filter_map(|(id, uid, _)| uid.map(|uid| (*id, uid)))
            .collect();
        for (_, uid) in &deleting {
            self.to_trash(uid)?;
        }
        self.connection.transaction(|| {
            for (id, uid, state) in &rows {
                if uid.is_none() || state == DELETING {
                    self.connection
                        .execute("DELETE FROM sessions WHERE id = ?1", &[Value::Int(*id)])
                        .map_err(db)?;
                }
            }
            self.connection
                .execute(
                    "UPDATE sessions SET state = 'closed' WHERE state = 'open'",
                    &[],
                )
                .map_err(db)?;
            Ok::<_, StoreError>(())
        })?;
        self.empty_trash()?;
        let known: BTreeSet<String> = self
            .all_rows()?
            .into_iter()
            .filter_map(|(_, uid, _)| uid.map(|uid| uid.to_string()))
            .collect();
        let sessions = self.root.join(SESSIONS_DIR);
        for entry in fs::read_dir(&sessions).map_err(io_error)?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !known.contains(&name) {
                remove_path(&entry.path()).map_err(io_error)?;
            }
        }
        for (id, uid, _) in self.all_rows()? {
            let Some(uid) = uid else {
                continue;
            };
            let places = self
                .connection
                .query(
                    "SELECT DISTINCT pane, segment FROM commands WHERE session_id = ?1",
                    &[Value::Int(id)],
                    |row| {
                        (
                            u32::try_from(row.int(0)).unwrap_or(0),
                            u32::try_from(row.int(1)).unwrap_or(0),
                        )
                    },
                )
                .map_err(db)?;
            for (pane, segment) in places {
                if !self.segment_path(&uid, pane, segment).is_file() {
                    self.connection
                        .execute(
                            "DELETE FROM commands WHERE session_id = ?1 AND pane = ?2 AND segment = ?3",
                            &[
                                Value::Int(id),
                                Value::Int(i64::from(pane)),
                                Value::Int(i64::from(segment)),
                            ],
                        )
                        .map_err(db)?;
                }
            }
            let bytes: u64 = self.segments(&uid).iter().map(|(_, _, size)| size).sum();
            self.connection
                .execute(
                    "UPDATE sessions SET bytes = ?2 WHERE id = ?1",
                    &[
                        Value::Int(id),
                        Value::Int(i64::try_from(bytes).unwrap_or(0)),
                    ],
                )
                .map_err(db)?;
        }
        self.compact()
    }

    fn usage(&self) -> Result<Usage, StoreError> {
        let sessions = self
            .connection
            .query_int(
                "SELECT COUNT(*) FROM sessions WHERE state != 'deleting'",
                &[],
            )
            .map_err(db)?
            .unwrap_or(0);
        let bytes = self
            .connection
            .query_int(
                "SELECT COALESCE(SUM(bytes), 0) FROM sessions WHERE state != 'deleting'",
                &[],
            )
            .map_err(db)?
            .unwrap_or(0);
        Ok(Usage {
            sessions: usize::try_from(sessions).unwrap_or(0),
            total_bytes: u64::try_from(bytes).unwrap_or(0) + self.index_bytes(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustle_session::{NewSession, PaneKey, PaneTree};

    fn pane(suggestions: bool) -> SessionChange {
        SessionChange::Pane(PaneRecord {
            key: PaneKey(1),
            cwd: "/tmp".to_string(),
            shell: "zsh".to_string(),
            suggestions,
        })
    }

    fn stored_flags(store: &SqliteStore, uid: &SessionUid) -> Vec<bool> {
        store
            .load(uid)
            .unwrap()
            .unwrap()
            .panes
            .iter()
            .map(|pane| pane.suggestions)
            .collect()
    }

    #[test]
    fn version_one_indexes_gain_the_suggestions_column_turned_on() {
        let root = std::env::temp_dir().join(format!("rustle-schema-{}", std::process::id()));
        let uid = SessionUid::from_bytes([7; 16]);
        {
            let mut store = SqliteStore::open(&root).unwrap();
            store
                .create(&NewSession {
                    uid,
                    title: "zsh".to_string(),
                    layout: PaneTree::new().to_layout(),
                    created_ms: 1,
                })
                .unwrap();
            store.change(&uid, &pane(false)).unwrap();
        }
        let index = root.join(INDEX_FILE);
        Connection::open(&index)
            .unwrap()
            .batch("ALTER TABLE panes DROP COLUMN suggestions; DROP TABLE job_run_steps; DROP TABLE job_runs; DROP TABLE job_env; DROP TABLE job_variables; DROP TABLE job_steps; DROP TABLE jobs; DROP TABLE meta; PRAGMA user_version = 1;")
            .unwrap();
        let mut store = SqliteStore::open(&root).unwrap();
        assert_eq!(
            store
                .connection
                .query_int("PRAGMA user_version", &[])
                .unwrap(),
            Some(SCHEMA_VERSION)
        );
        assert_eq!(stored_flags(&store, &uid), [true]);
        store.change(&uid, &pane(false)).unwrap();
        assert_eq!(stored_flags(&store, &uid), [false]);
        drop(store);
        Connection::open(&index)
            .unwrap()
            .batch("PRAGMA user_version = 4;")
            .unwrap();
        assert!(SqliteStore::open(&root).is_err());
        fs::remove_dir_all(&root).unwrap();
    }
}
