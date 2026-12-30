//! Classic Windows owner's private Developer panel. Endpoints are never
//! included in the named renderer protocol or diagnostics.
use crate::{
    developer_config::Saved,
    developer_live::LiveEvents,
    developer_settings::{Draft, Settings},
    developer_settings_view::{Editor, Intent},
    native::Paths,
};
use eframe::egui;
use std::{
    sync::{atomic::{AtomicBool, Ordering}, mpsc, Arc},
    time::{Duration, Instant},
};

const JOB_LIMIT: Duration = Duration::from_secs(4);
const REVIEW_LIMIT: Duration = Duration::from_secs(30);
const NOT_SAVED: &str = "Developer Settings were not changed.";

struct Job {
    receiver: mpsc::Receiver<Result<Saved, String>>,
    revoked: Arc<AtomicBool>,
    expires: Instant,
}
impl Job {
    fn start(
        ctx: egui::Context, run: impl FnOnce(&AtomicBool, Instant) -> Result<Saved, String> + Send + 'static,
    ) -> Result<Self, &'static str> {
        let expires = Instant::now() + JOB_LIMIT;
        let revoked = Arc::new(AtomicBool::new(false));
        let (send, receiver) = mpsc::sync_channel(1);
        let cancel = revoked.clone();
        let repaint = ctx.clone();
        std::thread::Builder::new().name("pressense-developer-settings".into()).spawn(move || {
            let result = run(&cancel, expires);
            let _ = send.send(result);
            repaint.request_repaint();
        }).map_err(|_| "Couldn't open the private Developer Settings.")?;
        ctx.request_repaint_after(JOB_LIMIT);
        Ok(Self { receiver, revoked, expires })
    }

    fn cancel(&self) { self.revoked.store(true, Ordering::Release); }
}
impl Drop for Job {
    fn drop(&mut self) { self.cancel(); }
}

#[derive(Clone, Copy)]
struct Foreground(usize);
impl Foreground {
    fn current() -> Option<Self> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
        // The handle is used only for identity; no window is messaged/changed.
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_null() { return None; }
        let mut pid = 0;
        if unsafe { GetWindowThreadProcessId(hwnd, &mut pid) } == 0 || pid != std::process::id()
            || !unsafe { crate::control::pipe::ps_local_session() } {
            return None;
        }
        Some(Self(hwnd as usize))
    }

    fn matches(self) -> bool { Self::current().is_some_and(|value| value.0 == self.0) }
}

#[derive(Default)]
pub(super) struct Pane {
    revision: u64,
    saved: Option<Arc<Saved>>,
    draft: Option<Draft>,
    editor: Editor,
    review: Option<(u64, Instant, Settings)>,
    job: Option<Job>,
    message: Option<String>,
    changed: bool,
}

impl Pane {
    // The owner loads these only on request. Never read endpoints or count a draft.
    pub(super) fn saved_webhook_count(&self) -> Option<usize> {
        self.saved.as_ref().map(|saved| saved.settings.webhook_count())
    }

    pub(super) fn hide(&mut self) {
        self.editor.retire();
        self.draft = None;
        self.review = None;
        self.changed = false;
        // Keep the one physical worker slot until it really responds.
        if let Some(job) = &self.job { job.cancel(); }
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, paths: &Paths, allowed: bool,
        events: &LiveEvents, revoke_native: impl FnOnce(),
    ) {
        if !allowed {
            self.hide();
            ui.label("Developer Events settings require the active Classic window in an unlocked local session.");
            return;
        }
        let Some(foreground) = Foreground::current() else {
            self.hide();
            ui.label("Return to the active local PresSense window to change these settings.");
            return;
        };
        if let Some(job) = &self.job {
            match job.receiver.try_recv() {
                Ok(result) => {
                    self.job = None;
                    match result {
                        Ok(settings) => {
                            let was_open = self.saved.is_some();
                            self.saved = Some(Arc::new(settings));
                            self.revision = self.revision.saturating_add(1);
                            self.draft = None;
                            self.changed = false;
                            if was_open {
                                self.message = Some("Saved. Stop and start monitoring to apply Developer Events.".into());
                            }
                        }
                        Err(message) => {
                            self.saved = None; // reload before any further edits
                            self.draft = None;
                            self.changed = false;
                            self.message = Some(message);
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    if Instant::now() >= job.expires {
                        job.cancel();
                        ui.label("Still closing the private settings task. No new changes can start yet.");
                    } else {
                        ui.label("Checking private Developer Settings…");
                    }
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.job = None;
                    self.saved = None;
                    self.draft = None;
                    self.message = Some("Reopen Developer Events settings before trying again.".into());
                }
            }
        }
        if let Some(message) = &self.message { ui.label(message); }
        let Some(base) = self.saved.as_ref().cloned() else {
            if ui.button("Configure Developer Events").clicked() {
                let paths = paths.clone();
                self.message = None;
                match Job::start(ui.ctx().clone(), move |cancel, expires| {
                    if cancel.load(Ordering::Acquire) || Instant::now() >= expires {
                        return Err(NOT_SAVED.into());
                    }
                    Saved::load(&paths)
                }) {
                    Ok(job) => { self.job = Some(job); }
                    Err(message) => { self.message = Some(message.into()); }
                }
            }
            return;
        };
        if self.review.as_ref().is_some_and(|(revision, expires, _)| *revision != self.revision || Instant::now() >= *expires) {
            self.review = None;
        }
        if let Some((revision, _, proposed)) = &self.review {
            if let Ok(summary) = Draft::new(*revision, proposed, true, false).snapshot() {
                crate::developer_settings_view::review_summary(ui, &summary);
            }
            ui.label("Saving these settings won't send a test event. Any previous event stream will close. Only newly confirmed live events can be sent after monitoring restarts.");
            if ui.button("Save Developer Events settings").clicked() {
                let Some((_, expires, settings)) = self.review.take() else { return; };
                let paths = paths.clone();
                let Some(guard) = events.begin_config_save() else {
                    self.message = Some("An earlier private settings operation is still closing.".into());
                    return;
                };
                revoke_native();
                let started = Job::start(ui.ctx().clone(), move |cancel, job_limit| {
                    if !guard.permits() { return Err(NOT_SAVED.into()); }
                    let staged = base.stage(&paths, settings)?;
                    staged.commit(|| foreground.matches() && guard.permits() && !cancel.load(Ordering::Acquire)
                        && Instant::now() < expires.min(job_limit))
                });
                match started {
                    Ok(job) => self.job = Some(job),
                    Err(message) => self.message = Some(message.into()),
                }
                self.draft = None;
                self.changed = false;
            } else if ui.button("Cancel review").clicked() {
                self.review = None;
                self.draft = None;
                self.changed = false;
            }
            return;
        }
        let ready = events.observing();
        let revision = self.revision;
        let draft = self.draft.get_or_insert_with(|| Draft::new(revision, &base.settings, true, ready));
        let Ok(view) = draft.snapshot() else {
            ui.label("PresSense couldn't verify the private Developer Settings.");
            return;
        };
        let mut intent = None;
        self.editor.show(ui, &view, self.changed, true, |requested| intent = Some(requested));
        match intent {
            Some(Intent::Edit { revision, operation }) => {
                match draft.edit(revision, operation) {
                    Ok(()) => {
                        self.changed = true;
                        self.message = None;
                    }
                    Err(_) => self.message = Some("That setting wasn't accepted. Check the destination format or reopen this panel.".into()),
                }
            }
            Some(Intent::Discard { revision }) if revision == self.revision => {
                self.draft = None;
                self.changed = false;
                self.message = None;
            }
            Some(Intent::Review { revision }) if revision == self.revision && self.changed => {
                if let Some(next) = self.draft.take().and_then(|draft| draft.prepare_save(revision).ok()) {
                    self.review = Some((revision, Instant::now() + REVIEW_LIMIT, next));
                }
            }
            _ => {}
        }
    }
}


// Separate transient owner session, sharing the real typed settings,
// protected sidecar and one actual settings-worker type with Classic.
#[cfg(any(test, pressense_transient, debug_assertions))]
pub(super) mod remote {
    use super::*;
    use crate::developer_view_wire::{Feedback, Operation, Projection, Request, Scope};

    enum JobKind { Open, Save }
    struct Offered {
        token: u64,
        deadline: Instant,
        settings: Settings,
    }

    #[derive(Default)]
    pub(in crate::app) struct Remote {
        scope: Option<Scope>,
        ever: u64,
        last_request: u64,
        base: Option<Arc<Saved>>,
        draft: Option<Draft>,
        offered: Option<Offered>,
        stage: Option<(Scope, JobKind, Job)>,
        view: Projection,
    }

    impl Remote {
        pub(in crate::app) fn maintain(&mut self, scope: Option<Scope>, now: Instant) -> Option<Instant> {
            if self.scope != scope {
                self.scope = scope;
                self.last_request = 0;
                self.base = None;
                self.draft = None;
                self.offered = None;
                self.view = Projection::default();
                if let Some((_, _, job)) = &self.stage { job.cancel(); }
            }
            if let Some((old_scope, kind, job)) = &self.stage {
                match job.receiver.try_recv() {
                    Ok(result) => {
                        match result {
                            Ok(value) if Some(*old_scope) == scope => {
                                if let Some(revision) = self.ever.checked_add(1) {
                                    self.ever = revision;
                                    self.base = Some(Arc::new(value));
                                    self.view.revision = revision;
                                    self.view.feedback = if matches!(kind, JobKind::Save) { Feedback::Saved } else { Feedback::Editing };
                                    self.project_saved();
                                } else { self.view.feedback = Feedback::Unavailable; }
                            }
                            Err(_) if Some(*old_scope) == scope => {
                                self.base = None;
                                self.draft = None;
                                self.view.feedback = Feedback::Unavailable;
                                self.project_saved();
                            }
                            _ => {}
                        }
                        self.stage = None;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        if Some(*old_scope) == scope {
                            self.view.feedback = Feedback::Unavailable;
                            self.base = None;
                            self.draft = None;
                            self.project_saved();
                        }
                        self.stage = None;
                    }
                    Err(mpsc::TryRecvError::Empty) if now >= job.expires => job.cancel(),
                    Err(mpsc::TryRecvError::Empty) => {}
                }
            }
            if self.offered.as_ref().is_some_and(|offer| now >= offer.deadline) {
                self.offered = None;
                self.project_saved();
                self.view.changed = false;
                self.view.feedback = Feedback::Editing;
            }
            self.stage.as_ref().map(|(_, _, stage)| stage.expires).filter(|end| *end > now)
                .into_iter().chain(self.offered.as_ref().map(|offer| offer.deadline)).min()
        }

        pub(in crate::app) fn dispatch(&mut self, request: Request, paths: &Paths, events: &LiveEvents,
            now: Instant, currently_authorized: crate::alerts::PreviewGuard, ctx: egui::Context,
            revoke_native: impl FnOnce(),
        ) {
            if self.scope != Some(request.scope) || request.id <= self.last_request || !currently_authorized() { return; }
            self.last_request = request.id;
            self.view.request = request.id;
            if self.stage.is_some() { return; }
            match request.operation {
                Operation::Open if request.revision == 0 => {
                    let paths = paths.clone();
                    self.base = None;
                    self.draft = None;
                    self.offered = None;
                    self.view.feedback = Feedback::Checking;
                    self.view.changed = false;
                    self.stage = Job::start(ctx, move |cancel, expires| {
                        if cancel.load(Ordering::Acquire) || Instant::now() >= expires || !currently_authorized() {
                            return Err(NOT_SAVED.into());
                        }
                        Saved::load(&paths)
                    }).ok().map(|job| (request.scope, JobKind::Open, job));
                    if self.stage.is_none() { self.view.feedback = Feedback::Unavailable; }
                }
                op if request.revision == self.view.revision => {
                    let Some(base) = self.base.as_ref().cloned() else { return; };
                    match op {
                        Operation::Edit(edit) => {
                            if self.offered.is_some() { return; }
                            let draft = self.draft.get_or_insert_with(|| {
                                Draft::new(request.revision, &base.settings, true, events.observing())
                            });
                            if draft.edit(request.revision, edit).is_ok() {
                                if let Ok(snapshot) = draft.snapshot() { self.view.update(&snapshot); }
                                self.view.feedback = Feedback::Editing;
                                self.view.changed = true;
                            } else {
                                self.view.feedback = Feedback::Conflict;
                            }
                        }
                        Operation::Discard => {
                            self.offered = None;
                            self.draft = None;
                            self.project_saved();
                            self.view.changed = false;
                            self.view.feedback = Feedback::Editing;
                        }
                        Operation::Review if self.view.changed && self.offered.is_none() => {
                            if let Some(next) = self.draft.take().and_then(|draft| draft.prepare_save(request.revision).ok()) {
                                if let Some(token) = self.ever.checked_add(1) {
                                    self.ever = token;
                                    self.offered = Some(Offered { token, deadline: now + REVIEW_LIMIT, settings: next });
                                    self.view.feedback = Feedback::Review;
                                }
                            }
                        }
                        Operation::Confirm(token) => {
                            let offer = self.offered.take().filter(|offer| offer.token == token && now < offer.deadline);
                            self.draft = None;
                            self.view.changed = false;
                            let Some(offer) = offer else {
                                self.project_saved();
                                self.view.feedback = Feedback::Conflict;
                                return;
                            };
                            let Some(config_guard) = events.begin_config_save() else {
                                self.project_saved();
                                self.view.feedback = Feedback::Unavailable;
                                return;
                            };
                            revoke_native();
                            self.view.feedback = Feedback::Saving;
                            let paths = paths.clone();
                            self.stage = Job::start(ctx, move |cancel, expires| {
                                if !config_guard.permits() { return Err(NOT_SAVED.into()); }
                                let file = base.stage(&paths, offer.settings)?;
                                file.commit(|| currently_authorized() && config_guard.permits()
                                    && !cancel.load(Ordering::Acquire) && Instant::now() < expires.min(offer.deadline))
                            }).ok().map(|job| (request.scope, JobKind::Save, job));
                            if self.stage.is_none() {
                                self.project_saved();
                                self.view.feedback = Feedback::Unavailable;
                            }
                        }
                        _ => {}
                    }
                }
                Operation::Confirm(_) => {
                    self.offered = None;
                    self.draft = None;
                    self.view.changed = false;
                    self.project_saved();
                    self.view.feedback = Feedback::Conflict;
                }
                _ => { self.view.feedback = Feedback::Conflict; }
            }
        }

        pub(in crate::app) fn projection(&self, events: &LiveEvents) -> Option<Projection> {
            let scope = self.scope?;
            let mut view = self.view.clone();
            view.pane = scope.pane;
            view.live = events.observing();
            view.review = self.offered.as_ref().map(|offer| offer.token);
            Some(view)
        }

        fn project_saved(&mut self) {
            if let Some(base) = &self.base {
                if let Ok(snapshot) = Draft::new(self.view.revision, &base.settings, true, false).snapshot() {
                    self.view.update(&snapshot);
                }
            } else {
                self.view.enabled = false;
                self.view.configured = 0;
                self.view.readers = 0;
                self.view.revision = 0;
            }
        }
    }

    #[test]
    fn developer_split_review_is_discarded_on_navigation_and_has_no_saved_url_projection() {
        use crate::developer_event_wire::EventName;
        use crate::developer_settings::UiEdit;
        let mut owner = Remote::default();
        let events = LiveEvents::default();
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::new(temp.path().join("not-executed"), temp.path().into(), true);
        let now = Instant::now();
        let a = Scope { generation: 1, focus: 2, pane: 3 };
        let next = Scope { generation: 1, focus: 2, pane: 5 };
        owner.maintain(Some(a), now);
        // The absent store is inert: no protection calls, no files created.
        owner.base = Some(Arc::new(Saved::load(&paths).unwrap()));
        owner.ever = 1;
        owner.view.revision = 1;
        let ctx = egui::Context::default();
        for (i, op) in [
            Operation::Edit(UiEdit::AllowEvents(true)),
            Operation::Edit(UiEdit::ReplaceWebhook { event: EventName::PresenceAway,
                exact_endpoint: "https://example.net/fixture-secret".into(), allow_same_host: false }),
            Operation::Review,
        ].into_iter().enumerate() {
            owner.dispatch(Request { scope: a, id: i as u64 + 1, revision: 1, operation: op },
                &paths, &events, now, Arc::new(|| true), ctx.clone(), || panic!("unconfirmed edit cannot disable the producer"));
        }
        let projected = owner.projection(&events).unwrap();
        let ticket = projected.review.expect("exact owner-owned Review token");
        assert_eq!(projected.feedback, Feedback::Review);
        assert_eq!(projected.configured, 1);
        assert!(!serde_json::to_string(&projected).unwrap().contains("fixture-secret"));
        owner.dispatch(Request { scope: a, id: 4, revision: 1, operation: Operation::Confirm(ticket + 1) },
            &paths, &events, now, Arc::new(|| true), ctx.clone(), || panic!("unconfirmed edit cannot disable the producer"));
        let refused = owner.projection(&events).unwrap();
        assert_eq!(refused.feedback, Feedback::Conflict);
        assert!(refused.review.is_none() && !refused.changed && !refused.enabled && refused.configured == 0);
        owner.maintain(Some(next), now);
        owner.dispatch(Request { scope: a, id: 5, revision: 1, operation: Operation::Confirm(ticket) },
            &paths, &events, now, Arc::new(|| panic!("no previous pane confirmation")), ctx, || panic!("old pane cannot disable the producer"));
        assert!(owner.projection(&events).unwrap().review.is_none());
        assert!(owner.stage.is_none() && std::fs::read_dir(temp.path()).unwrap().next().is_none());
    }

    #[test]
    fn developer_split_wrong_focus_or_pane_is_inert_before_file_work() {
        let mut owner = Remote::default();
        let events = LiveEvents::default();
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::new(temp.path().join("not-executed"), temp.path().into(), true);
        let a = Scope { generation: 1, focus: 2, pane: 3 };
        let wrong = Scope { generation: 1, focus: 2, pane: 4 };
        owner.maintain(Some(a), Instant::now());
        owner.dispatch(Request { scope: wrong, id: 1, revision: 0, operation: Operation::Open }, &paths,
            &events, Instant::now(), Arc::new(|| panic!("a wrong scope must be denied first")), egui::Context::default(), || panic!("wrong scope"));
        assert_eq!(owner.projection(&events).unwrap().feedback, Feedback::Closed);
        assert!(owner.stage.is_none());
        owner.dispatch(Request { scope: a, id: 2, revision: 0, operation: Operation::Open }, &paths,
            &events, Instant::now(), Arc::new(|| false), egui::Context::default(), || panic!("unverified scope"));
        assert!(owner.stage.is_none());
        assert!(owner.maintain(None, Instant::now()).is_none());
        assert!(owner.projection(&events).is_none());
        assert!(std::fs::read_dir(temp.path()).unwrap().next().is_none());
    }
}
