#![forbid(unsafe_code)]

mod library;
mod record;
mod redact;
mod retention;
mod store;
mod tracker;
mod tree;

pub use library::{Library, RECORDED_LINES, RESTORED_LINES, pane_blocks, recordable};
pub use record::{
    CommandRecord, DeleteReport, NewSession, PaneRecord, RestoredSession, SessionChange,
    SessionState, SessionSummary, SessionUid, StoreError, StoredSession, Usage, duration_millis,
    millis,
};
pub use redact::Redactor;
pub use retention::{Retention, RetentionPlan, plan};
pub use store::SessionStore;
pub use tracker::{Snapshot, Tracker};
pub use tree::{Branch, CloseOutcome, Direction, PaneKey, PaneNode, PaneTree, Rect, SplitAxis};
