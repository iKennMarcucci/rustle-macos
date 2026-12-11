#![allow(unsafe_code)]

use std::ffi::{CStr, CString, c_char, c_int};
use std::fmt;
use std::marker::PhantomData;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr;

use rustle_session::StoreError;

const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_DONE: c_int = 101;
const SQLITE_NULL: c_int = 5;
const SQLITE_OPEN_READWRITE: c_int = 0x0000_0002;
const SQLITE_OPEN_CREATE: c_int = 0x0000_0004;
const SQLITE_OPEN_NOMUTEX: c_int = 0x0000_8000;
const SQLITE_TRANSIENT: isize = -1;
const BUSY_TIMEOUT_MS: c_int = 2_000;

#[repr(C)]
struct RawDatabase {
    _private: [u8; 0],
}

#[repr(C)]
struct RawStatement {
    _private: [u8; 0],
}

#[link(name = "sqlite3")]
unsafe extern "C" {
    fn sqlite3_open_v2(
        filename: *const c_char,
        database: *mut *mut RawDatabase,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_close_v2(database: *mut RawDatabase) -> c_int;
    fn sqlite3_errmsg(database: *mut RawDatabase) -> *const c_char;
    fn sqlite3_busy_timeout(database: *mut RawDatabase, milliseconds: c_int) -> c_int;
    fn sqlite3_changes(database: *mut RawDatabase) -> c_int;
    fn sqlite3_prepare_v2(
        database: *mut RawDatabase,
        sql: *const c_char,
        bytes: c_int,
        statement: *mut *mut RawStatement,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_step(statement: *mut RawStatement) -> c_int;
    fn sqlite3_finalize(statement: *mut RawStatement) -> c_int;
    fn sqlite3_bind_int64(statement: *mut RawStatement, index: c_int, value: i64) -> c_int;
    fn sqlite3_bind_text(
        statement: *mut RawStatement,
        index: c_int,
        text: *const c_char,
        bytes: c_int,
        destructor: isize,
    ) -> c_int;
    fn sqlite3_bind_null(statement: *mut RawStatement, index: c_int) -> c_int;
    fn sqlite3_column_type(statement: *mut RawStatement, column: c_int) -> c_int;
    fn sqlite3_column_int64(statement: *mut RawStatement, column: c_int) -> i64;
    fn sqlite3_column_text(statement: *mut RawStatement, column: c_int) -> *const u8;
    fn sqlite3_column_bytes(statement: *mut RawStatement, column: c_int) -> c_int;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlError(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value<'a> {
    Int(i64),
    Text(&'a str),
    Null,
}

pub struct Connection {
    database: *mut RawDatabase,
}

struct Statement<'c> {
    raw: *mut RawStatement,
    connection: &'c Connection,
}

pub struct Row<'s> {
    raw: *mut RawStatement,
    _statement: PhantomData<&'s ()>,
}

impl fmt::Display for SqlError {
    /// Shows SQLite's message.
    ///
    /// # Arguments
    /// * `f` - The formatter.
    ///
    /// # Errors
    /// Propagates formatter errors.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SqlError {}

impl From<SqlError> for StoreError {
    fn from(error: SqlError) -> Self {
        StoreError::Database(error.0)
    }
}

impl From<i64> for Value<'_> {
    fn from(value: i64) -> Self {
        Value::Int(value)
    }
}

impl<'a> From<&'a str> for Value<'a> {
    fn from(value: &'a str) -> Self {
        Value::Text(value)
    }
}

impl<'a> From<Option<&'a str>> for Value<'a> {
    fn from(value: Option<&'a str>) -> Self {
        value.map_or(Value::Null, Value::Text)
    }
}

impl From<Option<i64>> for Value<'_> {
    fn from(value: Option<i64>) -> Self {
        value.map_or(Value::Null, Value::Int)
    }
}

impl Connection {
    /// Opens or creates a database file.
    ///
    /// # Arguments
    /// * `path` - The database file.
    ///
    /// # Returns
    /// The connection, with a busy timeout.
    ///
    /// # Errors
    /// Returns SQLite's message when the file cannot be opened.
    pub fn open(path: &Path) -> Result<Self, SqlError> {
        let name = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| SqlError("path contains a NUL byte".to_string()))?;
        let mut database = ptr::null_mut();
        let flags = SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE | SQLITE_OPEN_NOMUTEX;
        let code = unsafe { sqlite3_open_v2(name.as_ptr(), &mut database, flags, ptr::null()) };
        let connection = Self { database };
        if code != SQLITE_OK {
            return Err(connection.error());
        }
        unsafe { sqlite3_busy_timeout(database, BUSY_TIMEOUT_MS) };
        Ok(connection)
    }

    /// Runs one statement to completion, ignoring rows.
    ///
    /// # Arguments
    /// * `sql` - The statement.
    /// * `params` - Values for `?1`, `?2`, ...
    ///
    /// # Returns
    /// The number of rows changed.
    ///
    /// # Errors
    /// Returns SQLite's message.
    pub fn execute(&self, sql: &str, params: &[Value<'_>]) -> Result<usize, SqlError> {
        let statement = self.prepare(sql, params)?;
        while statement.step()? {}
        Ok(usize::try_from(unsafe { sqlite3_changes(self.database) }).unwrap_or(0))
    }

    /// Runs a query and maps every row.
    ///
    /// # Arguments
    /// * `sql` - The query.
    /// * `params` - Values for `?1`, `?2`, ...
    /// * `map` - Turns a row into a value.
    ///
    /// # Returns
    /// The mapped rows in order.
    ///
    /// # Errors
    /// Returns SQLite's message.
    pub fn query<T>(
        &self,
        sql: &str,
        params: &[Value<'_>],
        mut map: impl FnMut(&Row<'_>) -> T,
    ) -> Result<Vec<T>, SqlError> {
        let statement = self.prepare(sql, params)?;
        let mut rows = Vec::new();
        while statement.step()? {
            rows.push(map(&Row {
                raw: statement.raw,
                _statement: PhantomData,
            }));
        }
        Ok(rows)
    }

    /// Runs a query that yields one integer.
    ///
    /// # Arguments
    /// * `sql` - The query.
    /// * `params` - Values for `?1`, `?2`, ...
    ///
    /// # Returns
    /// The first column of the first row, or `None` without rows.
    ///
    /// # Errors
    /// Returns SQLite's message.
    pub fn query_int(&self, sql: &str, params: &[Value<'_>]) -> Result<Option<i64>, SqlError> {
        Ok(self
            .query(sql, params, |row| row.int(0))?
            .into_iter()
            .next())
    }

    /// Runs several statements separated by semicolons.
    ///
    /// # Arguments
    /// * `sql` - The statements.
    ///
    /// # Errors
    /// Returns SQLite's message from the first failing statement.
    pub fn batch(&self, sql: &str) -> Result<(), SqlError> {
        let text = CString::new(sql).map_err(|_| SqlError("SQL contains a NUL byte".into()))?;
        let mut cursor = text.as_ptr();
        loop {
            let mut raw = ptr::null_mut();
            let mut tail = ptr::null();
            let code =
                unsafe { sqlite3_prepare_v2(self.database, cursor, -1, &mut raw, &mut tail) };
            if code != SQLITE_OK {
                return Err(self.error());
            }
            if raw.is_null() {
                return Ok(());
            }
            let statement = Statement {
                raw,
                connection: self,
            };
            while statement.step()? {}
            drop(statement);
            if tail.is_null() || unsafe { *tail } == 0 {
                return Ok(());
            }
            cursor = tail;
        }
    }

    /// Runs a closure inside an immediate transaction, rolling back when it fails.
    ///
    /// # Arguments
    /// * `body` - The work to do.
    ///
    /// # Returns
    /// The closure's value once committed.
    ///
    /// # Errors
    /// Returns the closure's error or SQLite's message.
    pub fn transaction<T, E: From<SqlError>>(
        &self,
        body: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        self.batch("BEGIN IMMEDIATE")?;
        match body() {
            Ok(value) => {
                self.batch("COMMIT")?;
                Ok(value)
            }
            Err(error) => {
                let _ = self.batch("ROLLBACK");
                Err(error)
            }
        }
    }

    /// Compiles a statement and binds its parameters.
    ///
    /// # Arguments
    /// * `sql` - One statement.
    /// * `params` - Values for `?1`, `?2`, ...
    ///
    /// # Returns
    /// The statement, ready to step.
    ///
    /// # Errors
    /// Returns SQLite's message.
    fn prepare(&self, sql: &str, params: &[Value<'_>]) -> Result<Statement<'_>, SqlError> {
        let text = CString::new(sql).map_err(|_| SqlError("SQL contains a NUL byte".into()))?;
        let mut raw = ptr::null_mut();
        let code = unsafe {
            sqlite3_prepare_v2(self.database, text.as_ptr(), -1, &mut raw, ptr::null_mut())
        };
        if code != SQLITE_OK || raw.is_null() {
            return Err(self.error());
        }
        let statement = Statement {
            raw,
            connection: self,
        };
        for (index, value) in params.iter().enumerate() {
            statement.bind(index + 1, *value)?;
        }
        Ok(statement)
    }

    /// Reads SQLite's last error message.
    ///
    /// # Returns
    /// The message.
    fn error(&self) -> SqlError {
        if self.database.is_null() {
            return SqlError("out of memory".to_string());
        }
        let message = unsafe { CStr::from_ptr(sqlite3_errmsg(self.database)) };
        SqlError(message.to_string_lossy().into_owned())
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        unsafe { sqlite3_close_v2(self.database) };
    }
}

impl Statement<'_> {
    /// Binds one parameter.
    ///
    /// # Arguments
    /// * `index` - The 1-based parameter index.
    /// * `value` - The value; text is copied by SQLite.
    ///
    /// # Errors
    /// Returns SQLite's message.
    fn bind(&self, index: usize, value: Value<'_>) -> Result<(), SqlError> {
        let index = c_int::try_from(index).map_err(|_| SqlError("too many parameters".into()))?;
        let code = match value {
            Value::Int(number) => unsafe { sqlite3_bind_int64(self.raw, index, number) },
            Value::Null => unsafe { sqlite3_bind_null(self.raw, index) },
            Value::Text(text) => {
                let length =
                    c_int::try_from(text.len()).map_err(|_| SqlError("text too long".into()))?;
                unsafe {
                    sqlite3_bind_text(
                        self.raw,
                        index,
                        text.as_ptr().cast(),
                        length,
                        SQLITE_TRANSIENT,
                    )
                }
            }
        };
        if code == SQLITE_OK {
            Ok(())
        } else {
            Err(self.connection.error())
        }
    }

    /// Advances to the next row.
    ///
    /// # Returns
    /// True when a row is available, false when the statement is done.
    ///
    /// # Errors
    /// Returns SQLite's message.
    fn step(&self) -> Result<bool, SqlError> {
        match unsafe { sqlite3_step(self.raw) } {
            SQLITE_ROW => Ok(true),
            SQLITE_DONE => Ok(false),
            _ => Err(self.connection.error()),
        }
    }
}

impl Drop for Statement<'_> {
    fn drop(&mut self) {
        unsafe { sqlite3_finalize(self.raw) };
    }
}

impl Row<'_> {
    /// Reads an integer column.
    ///
    /// # Arguments
    /// * `column` - The 0-based column.
    ///
    /// # Returns
    /// The value; NULL reads as 0.
    pub fn int(&self, column: usize) -> i64 {
        let column = c_int::try_from(column).unwrap_or(c_int::MAX);
        unsafe { sqlite3_column_int64(self.raw, column) }
    }

    /// Reads an integer column that may be NULL.
    ///
    /// # Arguments
    /// * `column` - The 0-based column.
    ///
    /// # Returns
    /// The value, or `None` for NULL.
    pub fn opt_int(&self, column: usize) -> Option<i64> {
        (!self.is_null(column)).then(|| self.int(column))
    }

    /// Reads a text column.
    ///
    /// # Arguments
    /// * `column` - The 0-based column.
    ///
    /// # Returns
    /// The text; NULL reads as empty, invalid UTF-8 is replaced.
    pub fn text(&self, column: usize) -> String {
        let column = c_int::try_from(column).unwrap_or(c_int::MAX);
        let pointer = unsafe { sqlite3_column_text(self.raw, column) };
        if pointer.is_null() {
            return String::new();
        }
        let length =
            usize::try_from(unsafe { sqlite3_column_bytes(self.raw, column) }).unwrap_or(0);
        let bytes = unsafe { std::slice::from_raw_parts(pointer, length) };
        String::from_utf8_lossy(bytes).into_owned()
    }

    /// Reads a text column that may be NULL.
    ///
    /// # Arguments
    /// * `column` - The 0-based column.
    ///
    /// # Returns
    /// The text, or `None` for NULL.
    pub fn opt_text(&self, column: usize) -> Option<String> {
        (!self.is_null(column)).then(|| self.text(column))
    }

    /// Tells whether a column is NULL.
    ///
    /// # Arguments
    /// * `column` - The 0-based column.
    ///
    /// # Returns
    /// True for NULL.
    fn is_null(&self, column: usize) -> bool {
        let column = c_int::try_from(column).unwrap_or(c_int::MAX);
        unsafe { sqlite3_column_type(self.raw, column) == SQLITE_NULL }
    }
}
