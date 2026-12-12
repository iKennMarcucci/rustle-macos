#![forbid(unsafe_code)]

mod book;
mod file;
mod model;
mod rc;

pub use book::{
    ALIAS_FILE, AliasFs, Creation, FsError, FsErrorKind, MAX_FILE_BYTES, RcRemoval, RcStatus,
    SaveError, aliases_path, delete, load, offer_rc, rc_status, rc_targets, remove_rc_lines, save,
    set_rc,
};
pub use file::{AliasFile, HEADER, alias_line, single_quoted};
pub use model::{
    Alias, MAX_DESCRIPTION, MAX_NAME, MAX_VALUE, Problem, description_problem, name_problem,
    value_problem,
};
pub use rc::{
    BASH_LOGIN_FILES, BASH_RC, RC_LINE, RC_MARK, RcShell, RcState, RcTarget, ZSH_RC, bash_rc,
    rc_candidates, rc_state, with_rc_line, without_rc_line, zsh_rc,
};
