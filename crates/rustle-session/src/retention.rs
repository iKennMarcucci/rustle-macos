use std::time::Duration;

use crate::record::{SessionState, SessionSummary, SessionUid, duration_millis};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const MEGABYTE: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Retention {
    pub max_age: Duration,
    pub max_sessions: usize,
    pub max_session_bytes: u64,
    pub max_total_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RetentionPlan {
    pub delete: Vec<SessionUid>,
    pub trim: Vec<SessionUid>,
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            max_age: DAY * 30,
            max_sessions: 200,
            max_session_bytes: 10 * MEGABYTE,
            max_total_bytes: 512 * MEGABYTE,
        }
    }
}

impl RetentionPlan {
    /// Tells whether the plan changes nothing.
    ///
    /// # Returns
    /// True when there is nothing to delete or trim.
    pub fn is_empty(&self) -> bool {
        self.delete.is_empty() && self.trim.is_empty()
    }
}

/// Decides which sessions to delete or trim so the store keeps within its limits.
///
/// # Arguments
/// * `sessions` - Every stored session.
/// * `retention` - The limits.
/// * `now_ms` - The current time in Unix milliseconds.
///
/// # Returns
/// Old or least recently used closed, unpinned sessions to delete, and oversized sessions to trim.
pub fn plan(sessions: &[SessionSummary], retention: &Retention, now_ms: i64) -> RetentionPlan {
    let evictable =
        |session: &SessionSummary| !session.pinned && session.state == SessionState::Closed;
    let oldest_allowed = now_ms.saturating_sub(duration_millis(retention.max_age));
    let mut plan = RetentionPlan::default();
    let mut kept: Vec<&SessionSummary> = Vec::new();
    for session in sessions {
        if evictable(session) && session.last_active_ms < oldest_allowed {
            plan.delete.push(session.uid);
        } else {
            kept.push(session);
        }
    }
    let effective = |session: &SessionSummary| session.bytes.min(retention.max_session_bytes);
    let mut count = kept.len();
    let mut total: u64 = kept.iter().map(|session| effective(session)).sum();
    let mut candidates: Vec<&SessionSummary> = kept
        .iter()
        .copied()
        .filter(|session| evictable(session))
        .collect();
    candidates.sort_by_key(|session| (session.last_active_ms, session.uid));
    for session in candidates {
        if count <= retention.max_sessions && total <= retention.max_total_bytes {
            break;
        }
        plan.delete.push(session.uid);
        count -= 1;
        total -= effective(session);
    }
    plan.trim = kept
        .iter()
        .filter(|session| session.bytes > retention.max_session_bytes)
        .map(|session| session.uid)
        .filter(|uid| !plan.delete.contains(uid))
        .collect();
    plan
}
