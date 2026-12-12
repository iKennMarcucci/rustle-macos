use std::time::Duration;

use futures::channel::oneshot;
use gpui::{
    AnyElement, App, AppContext, Context, ElementId, Entity, FocusHandle, Focusable, FontWeight,
    IntoElement, KeyBinding, MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Styled,
    Subscription, Task, Window, actions, div, prelude::*, px, relative,
};
use rustle_core::format;
use rustle_core::i18n::Text;
use rustle_core::ids::SessionId;
use rustle_core::metrics::{font_size, font_weight, size, spacing};
use rustle_session::{
    DeleteReport, Retention, SessionState, SessionSummary, SessionUid, StoreError, Tracker, Usage,
};
use rustle_ui::button::{Button, ButtonSize, ButtonVariant, IconButton};
use rustle_ui::icon::{Icon, IconView};
use rustle_ui::input::TextInput;
use rustle_ui::list::{ListRow, StatusDot};
use rustle_ui::overlay::{MenuAction, MenuEntry, Modal, PopoverMenu, ToastKind};
use rustle_ui::state::{ToHsla, UiExt};

use super::runs::AfterStop;
use super::{Session, Workspace, recording_uid};
use crate::actions::{NewIncognitoSession, NewSession};
use crate::purge;
use crate::recorder::{Recorder, now_ms};

const RENAME_CONTEXT: &str = "SessionRename";
const RELOAD_DELAY: Duration = Duration::from_millis(500);
const METER_HEIGHT: f32 = 4.0;

actions!(sessions, [ConfirmRename, CancelRename]);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RowRef {
    Open(SessionId),
    Stored(SessionUid),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Confirm {
    Delete(SessionUid),
    DeleteAll,
    Incognito(SessionId),
    Reset,
}

pub(super) struct Rename {
    row: RowRef,
    input: Entity<TextInput>,
    _blur: Subscription,
}

pub(super) struct History {
    summaries: Vec<SessionSummary>,
    usage: Usage,
    query: String,
    matches: Option<Vec<SessionUid>>,
    reload: Option<Task<()>>,
    reload_pending: bool,
    row_menu: Option<(RowRef, Point<Pixels>)>,
    add_menu: Option<Point<Pixels>>,
    renaming: Option<Rename>,
    confirm: Option<Confirm>,
    modal_focus: FocusHandle,
    opening: Option<SessionUid>,
}

impl History {
    /// Creates the empty state of the Sessions tab.
    ///
    /// # Arguments
    /// * `modal_focus` - The handle confirmations focus to receive Escape.
    ///
    /// # Returns
    /// No stored sessions known yet.
    pub(super) fn new(modal_focus: FocusHandle) -> Self {
        Self {
            summaries: Vec::new(),
            usage: Usage::default(),
            query: String::new(),
            matches: None,
            reload: None,
            reload_pending: false,
            row_menu: None,
            add_menu: None,
            renaming: None,
            confirm: None,
            modal_focus,
            opening: None,
        }
    }

    /// Returns the sidebar's search text, which every tab filters by.
    ///
    /// # Returns
    /// The text as typed.
    pub(super) fn query(&self) -> &str {
        &self.query
    }

    /// Tells whether the store holds closed sessions.
    ///
    /// # Returns
    /// True when the history list has rows.
    pub(super) fn has_closed(&self) -> bool {
        self.summaries
            .iter()
            .any(|summary| summary.state == SessionState::Closed)
    }
}

/// Binds Enter and Escape for the inline rename field.
///
/// # Arguments
/// * `cx` - Application context.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", ConfirmRename, Some(RENAME_CONTEXT)),
        KeyBinding::new("escape", CancelRename, Some(RENAME_CONTEXT)),
    ]);
}

/// Tells whether a text contains a query, ignoring case.
///
/// # Arguments
/// * `text` - The text.
/// * `query` - The trimmed query.
///
/// # Returns
/// True for an empty query or a match.
pub(super) fn folded_contains(text: &str, query: &str) -> bool {
    query.is_empty() || text.to_lowercase().contains(&query.to_lowercase())
}

/// Tells whether an open session passes the search.
///
/// # Arguments
/// * `title` - Its shown title.
/// * `uid` - Its stored id, when recorded.
/// * `query` - The trimmed query.
/// * `matches` - Stored sessions the store found for the query.
///
/// # Returns
/// True when the title or its recorded commands match.
fn open_visible(
    title: &str,
    uid: Option<SessionUid>,
    query: &str,
    matches: Option<&[SessionUid]>,
) -> bool {
    folded_contains(title, query)
        || uid.is_some_and(|uid| matches.is_some_and(|found| found.contains(&uid)))
}

/// Picks the closed sessions to list.
///
/// # Arguments
/// * `summaries` - Every stored session, pinned first, then newest.
/// * `query` - The trimmed query.
/// * `matches` - Stored sessions the store found for the query.
///
/// # Returns
/// The closed sessions that pass the search, in store order.
fn closed_rows<'a>(
    summaries: &'a [SessionSummary],
    query: &str,
    matches: Option<&[SessionUid]>,
) -> Vec<&'a SessionSummary> {
    summaries
        .iter()
        .filter(|summary| summary.state == SessionState::Closed)
        .filter(|summary| {
            query.is_empty() || matches.is_some_and(|found| found.contains(&summary.uid))
        })
        .collect()
}

/// Adds up the closed sessions.
///
/// # Arguments
/// * `summaries` - Every stored session.
///
/// # Returns
/// Their count and size.
fn closed_totals(summaries: &[SessionSummary]) -> (usize, u64) {
    summaries
        .iter()
        .filter(|summary| summary.state == SessionState::Closed)
        .fold((0, 0), |(count, bytes), summary| {
            (count + 1, bytes + summary.bytes)
        })
}

/// Builds the element id of a stored session's row part.
///
/// # Arguments
/// * `part` - Which part, such as `row` or `more`.
/// * `uid` - The stored session.
///
/// # Returns
/// A stable id.
fn stored_id(part: &str, uid: SessionUid) -> ElementId {
    ElementId::Name(format!("stored-{part}-{uid}").into())
}

impl Workspace {
    /// Reads the stored sessions, the storage use and the search matches again.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    pub(super) fn reload_history(&mut self, cx: &mut Context<Self>) {
        let Some(recorder) = cx.try_global::<Recorder>() else {
            return;
        };
        let query = self.history.query.trim().to_string();
        let reply = recorder.query(move |library| {
            let matches = (!query.is_empty()).then(|| library.search(&query).unwrap_or_default());
            (
                library.list().unwrap_or_default(),
                library.usage().unwrap_or_default(),
                matches,
            )
        });
        self.history.reload = Some(cx.spawn(async move |this, cx| {
            let Ok((summaries, usage, matches)) = reply.await else {
                return;
            };
            this.update(cx, |this, cx| {
                this.history.summaries = summaries;
                this.history.usage = usage;
                this.history.matches = matches;
                cx.notify();
            })
            .ok();
        }));
    }

    /// Reloads the history shortly, once for a burst of writes.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    pub(super) fn schedule_reload(&mut self, cx: &mut Context<Self>) {
        if self.history.reload_pending {
            return;
        }
        self.history.reload_pending = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RELOAD_DELAY).await;
            this.update(cx, |this, cx| {
                this.history.reload_pending = false;
                this.reload_history(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Filters the session lists as the search text changes.
    ///
    /// # Arguments
    /// * `text` - The search text.
    /// * `cx` - The view's context.
    pub(super) fn search_changed(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.history.query == text {
            return;
        }
        self.history.query = text.to_string();
        self.history.matches = None;
        self.reload_history(cx);
        cx.notify();
    }

    /// Gives keyboard focus back to the visible terminal.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    pub(super) fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_pane() {
            Some(pane) => pane.focus_handle(cx).focus(window, cx),
            None => self.focus.focus(window, cx),
        }
    }

    /// Opens the menu of a session row.
    ///
    /// # Arguments
    /// * `row` - The session.
    /// * `position` - Where the menu opens, in window coordinates.
    /// * `cx` - The view's context.
    fn open_row_menu(&mut self, row: RowRef, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.history.row_menu = Some((row, position));
        cx.notify();
    }

    /// Opens the menu of the Sessions tab's add button.
    ///
    /// # Arguments
    /// * `position` - Where the menu opens, in window coordinates.
    /// * `cx` - The view's context.
    pub(super) fn open_add_menu(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.history.add_menu = Some(position);
        cx.notify();
    }

    /// Builds a menu entry that runs on the workspace.
    ///
    /// # Arguments
    /// * `label` - The visible text.
    /// * `icon` - The leading icon.
    /// * `cx` - The view's context.
    /// * `run` - The work to do.
    ///
    /// # Returns
    /// The menu action.
    pub(super) fn menu_action(
        &self,
        label: &str,
        icon: Icon,
        cx: &Context<Self>,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> MenuAction {
        let entity = cx.entity().downgrade();
        MenuAction::new(label.to_string(), move |window, cx| {
            entity.update(cx, |this, cx| run(this, window, cx)).ok();
        })
        .icon(icon)
    }

    /// Lists the actions of a session row.
    ///
    /// # Arguments
    /// * `row` - The session.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// Open, rename, pin, incognito or delete entries.
    fn row_entries(&self, row: RowRef, cx: &Context<Self>) -> Vec<MenuEntry> {
        let (pinned, incognito) = match row {
            RowRef::Open(id) => self.session(id).map_or((false, false), |session| {
                (session.pinned, session.incognito)
            }),
            RowRef::Stored(uid) => (
                self.history
                    .summaries
                    .iter()
                    .any(|summary| summary.uid == uid && summary.pinned),
                false,
            ),
        };
        let pin_label = cx.tr(if pinned { Text::Unpin } else { Text::Pin });
        let mut entries = Vec::new();
        if let RowRef::Stored(uid) = row {
            entries.push(MenuEntry::Action(self.menu_action(
                cx.tr(Text::OpenSession),
                Icon::Play,
                cx,
                move |this, window, cx| this.open_stored(uid, window, cx),
            )));
        }
        entries.extend([
            MenuEntry::Action(self.menu_action(
                cx.tr(Text::Rename),
                Icon::Pencil,
                cx,
                move |this, window, cx| this.start_rename(row, window, cx),
            )),
            MenuEntry::Action(
                self.menu_action(pin_label, Icon::Pin, cx, move |this, _, cx| {
                    this.toggle_pin(row, cx)
                })
                .disabled(incognito),
            ),
            MenuEntry::Separator,
        ]);
        entries.push(match row {
            RowRef::Open(id) => {
                let label = cx.tr(if incognito {
                    Text::IncognitoOff
                } else {
                    Text::IncognitoOn
                });
                MenuEntry::Action(self.menu_action(
                    label,
                    Icon::Incognito,
                    cx,
                    move |this, window, cx| this.request_incognito(id, !incognito, window, cx),
                ))
            }
            RowRef::Stored(uid) => MenuEntry::Action(
                self.menu_action(
                    cx.tr(Text::Delete),
                    Icon::Trash,
                    cx,
                    move |this, window, cx| this.ask(Confirm::Delete(uid), window, cx),
                )
                .danger(),
            ),
        });
        entries
    }

    /// Returns the title a session row shows.
    ///
    /// # Arguments
    /// * `row` - The session.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// Its name, or its last title.
    fn row_title(&self, row: RowRef, cx: &App) -> String {
        match row {
            RowRef::Open(id) => self
                .session(id)
                .map(|session| session.display_title(cx))
                .unwrap_or_default(),
            RowRef::Stored(uid) => self
                .history
                .summaries
                .iter()
                .find(|summary| summary.uid == uid)
                .map(|summary| summary.display_title().to_string())
                .unwrap_or_default(),
        }
    }

    /// Replaces a row's title with a field to rename the session.
    ///
    /// # Arguments
    /// * `row` - The session.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn start_rename(&mut self, row: RowRef, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.row_title(row, cx);
        let placeholder = cx.tr(Text::Name);
        let input = cx.new(|cx| {
            let mut input = TextInput::new(placeholder, cx);
            input.set_text_selected(&current, cx);
            input
        });
        let focus = input.focus_handle(cx);
        focus.focus(window, cx);
        let blur = cx.on_blur(&focus, window, |this, window, cx| {
            this.finish_rename(true, window, cx)
        });
        self.history.renaming = Some(Rename {
            row,
            input,
            _blur: blur,
        });
        cx.notify();
    }

    /// Ends renaming, storing the new name when asked; a blank name removes it.
    ///
    /// # Arguments
    /// * `save` - True to keep the typed name.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn finish_rename(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.history.renaming.take() else {
            return;
        };
        if save {
            let typed = rename.input.read(cx).text().trim().to_string();
            let name = (!typed.is_empty()).then_some(typed);
            let uid = match rename.row {
                RowRef::Open(id) => self.session_mut(id).and_then(|session| {
                    session.name = name.clone();
                    session.tracker.as_ref().map(Tracker::uid)
                }),
                RowRef::Stored(uid) => Some(uid),
            };
            if let (Some(uid), Some(recorder)) = (uid, cx.try_global::<Recorder>()) {
                recorder.write(move |library| library.rename(&uid, name.as_deref()));
            }
            self.reload_history(cx);
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Pins or unpins a session; pinned sessions are never removed by the limits.
    ///
    /// # Arguments
    /// * `row` - The session.
    /// * `cx` - The view's context.
    fn toggle_pin(&mut self, row: RowRef, cx: &mut Context<Self>) {
        let target = match row {
            RowRef::Open(id) => self.session_mut(id).and_then(|session| {
                session.pinned = !session.pinned;
                let pinned = session.pinned;
                session
                    .tracker
                    .as_ref()
                    .map(|tracker| (tracker.uid(), pinned))
            }),
            RowRef::Stored(uid) => self
                .history
                .summaries
                .iter()
                .find(|summary| summary.uid == uid)
                .map(|summary| (uid, !summary.pinned)),
        };
        if let (Some((uid, pinned)), Some(recorder)) = (target, cx.try_global::<Recorder>()) {
            recorder.write(move |library| library.pin(&uid, pinned));
        }
        self.reload_history(cx);
        cx.notify();
    }

    /// Turns incognito on or off, asking first when that deletes what was stored.
    ///
    /// # Arguments
    /// * `id` - The open session.
    /// * `on` - True for incognito.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn request_incognito(
        &mut self,
        id: SessionId,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let recorded = self
            .session(id)
            .is_some_and(|session| session.tracker.is_some());
        if on && recorded {
            self.ask(Confirm::Incognito(id), window, cx);
        } else {
            self.set_incognito(id, on, cx);
        }
    }

    /// Stops or starts recording an open session; turning it on deletes what was stored.
    ///
    /// # Arguments
    /// * `id` - The open session.
    /// * `on` - True for incognito.
    /// * `cx` - The view's context.
    fn set_incognito(&mut self, id: SessionId, on: bool, cx: &mut Context<Self>) {
        let Some(session) = self.session_mut(id) else {
            return;
        };
        if session.incognito == on {
            return;
        }
        session.incognito = on;
        session.pinned &= !on;
        let views: Vec<_> = session.panes.iter().map(|slot| slot.view.clone()).collect();
        if on {
            let tracker = session.tracker.take();
            session.layout_save = None;
            for view in &views {
                view.update(cx, |pane, _| pane.set_recording(false));
            }
            if let Some(tracker) = tracker {
                self.delete_stored(vec![tracker.uid()], false, cx);
            }
        } else if let Some(uid) = recording_uid(cx) {
            let (name, pinned) = (session.name.clone(), session.pinned);
            for view in &views {
                view.update(cx, |pane, _| pane.set_recording(true));
            }
            self.start_record(id, uid, cx);
            if let Some(recorder) = cx.try_global::<Recorder>() {
                recorder.write(move |library| {
                    library.rename(&uid, name.as_deref())?;
                    library.pin(&uid, pinned)
                });
            }
            self.reload_history(cx);
        }
        cx.notify();
    }

    /// Loads a closed session and opens it again to continue it.
    ///
    /// # Arguments
    /// * `uid` - The stored session.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn open_stored(&mut self, uid: SessionUid, window: &mut Window, cx: &mut Context<Self>) {
        if self.history.opening.is_some() {
            return;
        }
        let Some(recorder) = cx.try_global::<Recorder>() else {
            return;
        };
        self.history.opening = Some(uid);
        let reply = recorder.query(move |library| library.load(&uid));
        cx.spawn_in(window, async move |this, cx| {
            let loaded = reply.await;
            this.update_in(cx, |this, window, cx| {
                this.history.opening = None;
                match loaded {
                    Ok(Ok(Some(restored))) => this.resume_session(restored, window, cx),
                    _ => {
                        let message = cx.tr(Text::OpenFailed);
                        this.toasts
                            .update(cx, |toasts, cx| toasts.push(ToastKind::Error, message, cx));
                        this.reload_history(cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Deletes stored sessions and reports the outcome.
    ///
    /// # Arguments
    /// * `uids` - The sessions.
    /// * `report` - True to announce the space freed.
    /// * `cx` - The view's context.
    fn delete_stored(&mut self, uids: Vec<SessionUid>, report: bool, cx: &mut Context<Self>) {
        let Some(recorder) = cx.try_global::<Recorder>() else {
            return;
        };
        let reply = recorder.query(move |library| library.delete(&uids));
        self.await_delete(reply, report, cx);
    }

    /// Shows how a deletion ended and reloads the history.
    ///
    /// # Arguments
    /// * `reply` - The store's answer.
    /// * `report` - True to announce a success.
    /// * `cx` - The view's context.
    fn await_delete(
        &mut self,
        reply: oneshot::Receiver<Result<DeleteReport, StoreError>>,
        report: bool,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let outcome = reply.await;
            this.update(cx, |this, cx| {
                let toast = match outcome {
                    Ok(Ok(done)) if report => Some((
                        ToastKind::Success,
                        format::deleted(cx.language(), done.sessions, done.bytes_freed),
                    )),
                    Ok(Ok(_)) => None,
                    _ => Some((ToastKind::Error, cx.tr(Text::DeleteFailed).to_string())),
                };
                if let Some((kind, message)) = toast {
                    this.toasts
                        .update(cx, |toasts, cx| toasts.push(kind, message, cx));
                }
                this.reload_history(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Asks before removing every file Rustle keeps.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    pub(super) fn ask_reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask(Confirm::Reset, window, cx);
    }

    /// Closes every session, closes the store, removes every file Rustle keeps and quits.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    pub(super) fn reset_all(&mut self, cx: &mut Context<Self>) {
        self.sessions.clear();
        self.active = None;
        self.history = History::new(self.history.modal_focus.clone());
        let stopped = cx.try_global::<Recorder>().map(Recorder::stop);
        cx.spawn(async move |this, cx| {
            if let Some(stopped) = stopped {
                stopped.await.ok();
            }
            let report = cx
                .background_executor()
                .spawn(async move { purge::purge_home() })
                .await;
            this.update(cx, |this, cx| {
                if !report.failed() {
                    cx.quit();
                    return;
                }
                let message = purge::describe(cx.language(), &report).join("\n");
                this.toasts
                    .update(cx, |toasts, cx| toasts.push(ToastKind::Error, message, cx));
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Opens a confirmation.
    ///
    /// # Arguments
    /// * `confirm` - What would happen.
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn ask(&mut self, confirm: Confirm, window: &mut Window, cx: &mut Context<Self>) {
        self.history.confirm = Some(confirm);
        self.history.modal_focus.focus(window, cx);
        cx.notify();
    }

    /// Closes the confirmation without doing anything.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn dismiss_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history.confirm = None;
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Does what the confirmation asked about.
    ///
    /// # Arguments
    /// * `window` - The main window.
    /// * `cx` - The view's context.
    fn accept_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(confirm) = self.history.confirm.take() else {
            return;
        };
        match confirm {
            Confirm::Delete(uid) => self.delete_stored(vec![uid], true, cx),
            Confirm::DeleteAll => {
                if let Some(recorder) = cx.try_global::<Recorder>() {
                    let reply = recorder.query(|library| library.delete_history());
                    self.await_delete(reply, true, cx);
                }
            }
            Confirm::Incognito(id) => self.set_incognito(id, true, cx),
            Confirm::Reset => self.stop_all(AfterStop::Reset, window, cx),
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Renders the open menus and the confirmation over the window.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The overlays that are open.
    pub(super) fn render_overlays(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut overlays = Vec::new();
        if let Some((row, position)) = self.history.row_menu {
            let entries = self.row_entries(row, cx);
            let entity = cx.entity().downgrade();
            overlays.push(
                PopoverMenu::new("session-row-menu", entries, move |_, cx| {
                    entity
                        .update(cx, |this, cx| {
                            this.history.row_menu = None;
                            cx.notify();
                        })
                        .ok();
                })
                .at(position)
                .into_any_element(),
            );
        }
        if let Some(position) = self.history.add_menu {
            let entity = cx.entity().downgrade();
            let entries = vec![
                MenuEntry::Action(
                    MenuAction::new(cx.tr(Text::NewSession), |window, cx| {
                        window.dispatch_action(Box::new(NewSession), cx)
                    })
                    .icon(Icon::Terminal)
                    .shortcut("⌘T"),
                ),
                MenuEntry::Action(
                    MenuAction::new(cx.tr(Text::NewIncognitoSession), |window, cx| {
                        window.dispatch_action(Box::new(NewIncognitoSession), cx)
                    })
                    .icon(Icon::Incognito)
                    .shortcut("⇧⌘N"),
                ),
            ];
            overlays.push(
                PopoverMenu::new("session-add-menu", entries, move |_, cx| {
                    entity
                        .update(cx, |this, cx| {
                            this.history.add_menu = None;
                            cx.notify();
                        })
                        .ok();
                })
                .at(position)
                .into_any_element(),
            );
        }
        if let Some(confirm) = self.history.confirm {
            overlays.push(self.render_confirm(confirm, cx));
        }
        overlays.extend(self.render_alias_overlays(cx));
        overlays.extend(self.render_job_overlays(cx));
        overlays.extend(self.render_play_dialog(cx));
        overlays.extend(self.render_run_confirm(cx));
        overlays
    }

    /// Renders a confirmation dialog.
    ///
    /// # Arguments
    /// * `confirm` - What would happen.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The dialog.
    fn render_confirm(&self, confirm: Confirm, cx: &mut Context<Self>) -> AnyElement {
        let language = cx.language();
        let (title, body, accept) = match confirm {
            Confirm::Delete(_) => (
                Text::DeleteSessionTitle,
                cx.tr(Text::DeleteSessionBody).to_string(),
                Text::Delete,
            ),
            Confirm::DeleteAll => {
                let (count, bytes) = closed_totals(&self.history.summaries);
                (
                    Text::DeleteAllTitle,
                    format::delete_all_body(language, count, bytes),
                    Text::Delete,
                )
            }
            Confirm::Incognito(_) => (
                Text::IncognitoTitle,
                cx.tr(Text::IncognitoBody).to_string(),
                Text::TurnOn,
            ),
            Confirm::Reset => (
                Text::ResetTitle,
                cx.tr(Text::ResetBody).to_string(),
                Text::ResetConfirm,
            ),
        };
        let entity = cx.entity().downgrade();
        Modal::new("session-confirm", cx.tr(title), body, move |window, cx| {
            entity
                .update(cx, |this, cx| this.dismiss_confirm(window, cx))
                .ok();
        })
        .focus(self.history.modal_focus.clone())
        .action(
            Button::new("session-confirm-cancel", cx.tr(Text::Cancel))
                .variant(ButtonVariant::Secondary)
                .on_click(cx.listener(|this, _, window, cx| this.dismiss_confirm(window, cx))),
        )
        .action(
            Button::new("session-confirm-accept", cx.tr(accept))
                .variant(ButtonVariant::Danger)
                .on_click(cx.listener(|this, _, window, cx| this.accept_confirm(window, cx))),
        )
        .into_any_element()
    }

    /// Renders the open sessions, the history and the storage meter.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The Sessions tab body.
    pub(super) fn render_sessions(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.history.query.trim().to_string();
        let matches = self.history.matches.clone();
        let open: Vec<AnyElement> = self
            .sessions
            .iter()
            .filter(|session| {
                open_visible(
                    &session.display_title(cx),
                    session.tracker.as_ref().map(Tracker::uid),
                    &query,
                    matches.as_deref(),
                )
            })
            .map(|session| self.render_open_row(session, cx))
            .collect();
        let now = now_ms();
        let closed: Vec<AnyElement> =
            closed_rows(&self.history.summaries, &query, matches.as_deref())
                .into_iter()
                .map(|summary| self.render_stored_row(summary, now, cx))
                .collect();
        let headers = self.history.has_closed();
        let nothing = open.is_empty() && closed.is_empty();
        let theme = cx.theme().clone();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("session-list")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap(px(spacing::S2))
                    .overflow_y_scroll()
                    .when(headers && !open.is_empty(), |el| {
                        el.child(section(cx.tr(Text::OpenSessions), cx))
                    })
                    .children(open)
                    .when(!closed.is_empty(), |el| {
                        el.child(section(cx.tr(Text::SessionHistory), cx))
                    })
                    .children(closed)
                    .when(nothing, |el| {
                        el.child(
                            div()
                                .px(px(spacing::S12 + spacing::S6))
                                .py(px(spacing::S12))
                                .text_size(px(font_size::SM))
                                .text_color(theme.text.tertiary.hsla())
                                .child(cx.tr(Text::NoMatches)),
                        )
                    }),
            )
            .child(self.render_storage(cx))
            .into_any_element()
    }

    /// Renders an open session's row.
    ///
    /// # Arguments
    /// * `session` - The session.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The row, or the rename field while it is renamed.
    fn render_open_row(&self, session: &Session, cx: &Context<Self>) -> AnyElement {
        if session.run.is_some() {
            return self.render_run_row(session, cx);
        }
        let id = session.id;
        let row = RowRef::Open(id);
        if let Some(rename) = self.renaming(row) {
            return self.render_rename(rename, cx);
        }
        let icon = if session.incognito {
            Icon::Incognito
        } else {
            Icon::Terminal
        };
        let close_label = cx.tr(Text::CloseSession);
        let item = ListRow::new(("session", id.0), session.display_title(cx))
            .icon(icon)
            .when(session.incognito, |item| {
                item.subtitle(cx.tr(Text::Incognito))
            })
            .selected(self.active == Some(id))
            .trailing(
                div()
                    .flex()
                    .items_center()
                    .gap(px(spacing::S4))
                    .when(session.pinned, |el| el.child(pin_marker(cx)))
                    .child(
                        div()
                            .mr(px(spacing::S2))
                            .child(StatusDot::new(session.status(cx))),
                    )
                    .child(self.more_button(("session-more", id.0).into(), row, cx))
                    .child(
                        IconButton::new(("close-session", id.0), Icon::Close, close_label)
                            .size(ButtonSize::Small)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_session(id, window, cx);
                            })),
                    ),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.activate(id, window, cx)));
        self.with_context_menu(("session-row", id.0).into(), row, item, cx)
    }

    /// Renders the row of a session that shows a job run: no rename, pin or menu.
    ///
    /// # Arguments
    /// * `session` - The run session.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The row with the run's state and dot.
    fn render_run_row(&self, session: &Session, cx: &Context<Self>) -> AnyElement {
        let id = session.id;
        let run = self.run_view(session, cx.language());
        let item =
            ListRow::new(("session", id.0), session.display_title(cx))
                .icon(Icon::Jobs)
                .when_some(run.clone(), |item, (line, _)| item.subtitle(line))
                .selected(self.active == Some(id))
                .trailing(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(spacing::S4))
                        .children(run.map(|(_, status)| {
                            div().mr(px(spacing::S2)).child(StatusDot::new(status))
                        }))
                        .child(
                            IconButton::new(
                                ("close-session", id.0),
                                Icon::Close,
                                cx.tr(Text::CloseSession),
                            )
                            .size(ButtonSize::Small)
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.close_session(id, window, cx);
                                },
                            )),
                        ),
                )
                .on_click(cx.listener(move |this, _, window, cx| this.activate(id, window, cx)));
        div()
            .id(("run-session-row", id.0))
            .child(item)
            .into_any_element()
    }

    /// Renders a closed session's row.
    ///
    /// # Arguments
    /// * `summary` - The stored session.
    /// * `now` - The current time in Unix milliseconds.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The row, or the rename field while it is renamed.
    fn render_stored_row(
        &self,
        summary: &SessionSummary,
        now: i64,
        cx: &Context<Self>,
    ) -> AnyElement {
        let row = RowRef::Stored(summary.uid);
        if let Some(rename) = self.renaming(row) {
            return self.render_rename(rename, cx);
        }
        let language = cx.language();
        let subtitle = format!(
            "{} · {} · {}",
            format::ago(language, now, summary.last_active_ms),
            format::commands(language, summary.commands),
            format::size(language, summary.bytes)
        );
        let uid = summary.uid;
        let item = ListRow::new(stored_id("row", uid), summary.display_title().to_string())
            .icon(Icon::Terminal)
            .subtitle(subtitle)
            .on_click(cx.listener(move |this, _, window, cx| this.open_stored(uid, window, cx)))
            .trailing(
                div()
                    .flex()
                    .items_center()
                    .gap(px(spacing::S4))
                    .when(summary.pinned, |el| el.child(pin_marker(cx)))
                    .child(self.more_button(stored_id("more", summary.uid), row, cx)),
            );
        self.with_context_menu(stored_id("wrap", summary.uid), row, item, cx)
    }

    /// Returns the rename in progress for a row.
    ///
    /// # Arguments
    /// * `row` - The session.
    ///
    /// # Returns
    /// The rename, when that row is being renamed.
    fn renaming(&self, row: RowRef) -> Option<&Rename> {
        self.history
            .renaming
            .as_ref()
            .filter(|rename| rename.row == row)
    }

    /// Renders the inline rename field in place of a row.
    ///
    /// # Arguments
    /// * `rename` - The rename in progress.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The field, saving on Enter, blur or a click elsewhere and cancelling on Escape.
    fn render_rename(&self, rename: &Rename, cx: &Context<Self>) -> AnyElement {
        div()
            .key_context(RENAME_CONTEXT)
            .flex()
            .items_center()
            .h(px(size::LIST_ROW))
            .mx(px(spacing::S6))
            .px(px(spacing::S6))
            .on_mouse_down_out(
                cx.listener(|this, _, window, cx| this.finish_rename(true, window, cx)),
            )
            .on_action(cx.listener(|this, _: &ConfirmRename, window, cx| {
                this.finish_rename(true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &CancelRename, window, cx| {
                this.finish_rename(false, window, cx)
            }))
            .child(div().flex_1().child(rename.input.clone()))
            .into_any_element()
    }

    /// Renders the button that opens a row's menu.
    ///
    /// # Arguments
    /// * `id` - The button's element id.
    /// * `row` - The session.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The button.
    fn more_button(&self, id: ElementId, row: RowRef, cx: &Context<Self>) -> IconButton {
        IconButton::new(id, Icon::More, cx.tr(Text::SessionOptions))
            .size(ButtonSize::Small)
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.open_row_menu(row, window.mouse_position(), cx);
            }))
    }

    /// Opens a row's menu on a right click.
    ///
    /// # Arguments
    /// * `id` - The wrapper's element id.
    /// * `row` - The session.
    /// * `item` - The row.
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The wrapped row.
    fn with_context_menu(
        &self,
        id: ElementId,
        row: RowRef,
        item: ListRow,
        cx: &Context<Self>,
    ) -> AnyElement {
        div()
            .id(id)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.open_row_menu(row, event.position, cx)
                }),
            )
            .child(item)
            .into_any_element()
    }

    /// Renders the storage meter and the delete-all button.
    ///
    /// # Arguments
    /// * `cx` - The view's context.
    ///
    /// # Returns
    /// The footer.
    fn render_storage(&self, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let limit = Retention::default().max_total_bytes;
        let used = self.history.usage.total_bytes;
        let fraction = (used as f32 / limit as f32).clamp(0.0, 1.0);
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(spacing::S6))
            .px(px(spacing::S12 + spacing::S6))
            .py(px(spacing::S8))
            .border_t_1()
            .border_color(theme.border.subtle.hsla())
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(font_size::SM))
                    .text_color(theme.text.tertiary.hsla())
                    .child(cx.tr(Text::StorageUsed))
                    .child(format::storage(cx.language(), used, limit)),
            )
            .child(
                div()
                    .h(px(METER_HEIGHT))
                    .w_full()
                    .rounded(px(METER_HEIGHT / 2.0))
                    .bg(theme.surface[2].hsla())
                    .child(
                        div()
                            .h_full()
                            .w(relative(fraction))
                            .rounded(px(METER_HEIGHT / 2.0))
                            .bg(theme.accent.hsla()),
                    ),
            )
            .child(
                div().flex().justify_end().child(
                    Button::new("sessions-delete-all", cx.tr(Text::DeleteAll))
                        .variant(ButtonVariant::Ghost)
                        .size(ButtonSize::Small)
                        .icon(Icon::Trash)
                        .disabled(!self.history.has_closed())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.ask(Confirm::DeleteAll, window, cx)
                        })),
                ),
            )
            .into_any_element()
    }
}

/// Renders a list section title.
///
/// # Arguments
/// * `label` - The title.
/// * `cx` - Application context.
///
/// # Returns
/// The title row.
pub(super) fn section(label: &str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .flex_none()
        .px(px(spacing::S12 + spacing::S6))
        .pt(px(spacing::S8))
        .pb(px(spacing::S2))
        .text_size(px(font_size::SM))
        .font_weight(FontWeight(font_weight::SEMIBOLD))
        .text_color(theme.text.tertiary.hsla())
        .child(label.to_string())
        .into_any_element()
}

/// Renders the small marker of a pinned session.
///
/// # Arguments
/// * `cx` - Application context.
///
/// # Returns
/// The marker.
fn pin_marker(cx: &App) -> AnyElement {
    IconView::new(Icon::Pin, cx.theme().text.tertiary.hsla())
        .size(12.0)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(seed: u8, state: SessionState, bytes: u64) -> SessionSummary {
        SessionSummary {
            uid: SessionUid::from_bytes([seed; 16]),
            title: format!("zsh {seed}"),
            custom_title: None,
            created_ms: 0,
            last_active_ms: 0,
            pinned: false,
            state,
            bytes,
            commands: 0,
        }
    }

    #[test]
    fn searches_match_titles_and_stored_commands() {
        let uid = SessionUid::from_bytes([1; 16]);
        assert!(open_visible("Deploy", None, "", None));
        assert!(open_visible("Deploy", None, "deP", None));
        assert!(!open_visible("Deploy", None, "cargo", None));
        assert!(!open_visible("Deploy", Some(uid), "cargo", None));
        assert!(open_visible("Deploy", Some(uid), "cargo", Some(&[uid])));
        assert!(open_visible("Ñandú", None, "ñan", None));
    }

    #[test]
    fn history_lists_closed_sessions_that_match() {
        let sessions = vec![
            summary(1, SessionState::Open, 10),
            summary(2, SessionState::Closed, 20),
            summary(3, SessionState::Closed, 30),
        ];
        let all: Vec<u8> = closed_rows(&sessions, "", None)
            .iter()
            .map(|summary| summary.uid.to_string().as_bytes()[1])
            .collect();
        assert_eq!(all, vec![b'2', b'3']);
        let found = [sessions[2].uid, sessions[0].uid];
        let matched = closed_rows(&sessions, "x", Some(&found));
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].uid, sessions[2].uid);
        assert!(closed_rows(&sessions, "x", None).is_empty());
        assert_eq!(closed_totals(&sessions), (2, 50));
    }
}
