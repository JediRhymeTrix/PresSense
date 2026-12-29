//! Narrow owner-side Tune dispatch contract; not an IPC endpoint.
//!
//! The renderer may ask for an operation, never supply proof, source, a path,
//! sensor evidence, or access to a serial handle. Visibility and controller
//! identities must come from the owner. The controller still rechecks every
//! operation against its actual Tuning/Validation state.
#![cfg_attr(not(test), allow(dead_code))]

use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Stage { Sit, Lean, Away, Return }
impl Stage {
    pub(crate) const fn index(self) -> usize {
        match self { Self::Sit => 0, Self::Lean => 1, Self::Away => 2, Self::Return => 3 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    StartVerifiedPreview,
    Capture(Stage),
    Fit,
    StartHoldout,
    AdvanceHoldout,
    CheckSupport,
    // Tokens only identify the current owner's prompt. They are not evidence.
    RequestApply,
    ConfirmApply { request: u64 },
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome { Done, Confirm { request: u64 } }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal { NotCurrentView, UnauthorizedView, StaleRequest, StaleDraft, NoProof, NoConsent, Controller }
pub(crate) type Result<T> = std::result::Result<T, Refusal>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ApplyEvidence {
    // Opaque owner-only change counters. Never use a hash or ID supplied by view.
    pub draft: u64,
    pub source: u64,
    pub holdout: u64,
    pub display: u64,
}

pub(crate) trait Controller {
    fn draft_revision(&self) -> u64;
    fn stop(&mut self);
    fn start_verified_preview(&mut self) -> Result<()>;
    fn capture(&mut self, stage: Stage) -> Result<()>;
    fn fit(&mut self) -> Result<()>;
    fn start_holdout(&mut self) -> Result<()>;
    /// Mark the next owner-selected phase, never a renderer-selected label/time.
    fn advance_holdout(&mut self) -> Result<()>;
    fn check_support(&mut self) -> Result<()>;
    // Read-only. Must be None for practice, none/replay, stale source, failed
    // holdout, unsupported actuator route or maintenance/live monitor conflicts.
    fn eligible_for_apply(&self) -> Option<ApplyEvidence>;
    // Never replace canonical confirmation / apply_learned or CAS checks.
    // Recheck source, frozen draft, route, support and one-shot consent here.
    fn apply(&mut self, exact: ApplyEvidence) -> Result<()>;
}

const CONFIRM_WINDOW: Duration = Duration::from_secs(20);
#[derive(Clone, Copy)]
struct Prompt {
    request: u64,
    evidence: ApplyEvidence,
    when: Instant,
}

#[derive(Default)]
pub(crate) struct TuneOwner {
    current: Option<u64>,
    high_generation: u64,
    high_sequence: u64,
    focused_tune: bool,
    prompt: Option<Prompt>,
}

impl TuneOwner {
    pub(crate) fn attach(&mut self, controller: &mut impl Controller, generation: u64) -> Result<()> {
        // The process manager, not this reducer, proves the previous process
        // reaped and increments renderer generations.
        if self.current.is_some() || generation <= self.high_generation {
            return Err(Refusal::NotCurrentView);
        }
        self.high_generation = generation;
        self.high_sequence = 0;
        self.focused_tune = false;
        self.prompt = None;
        self.current = Some(generation);
        // Start from no Tune capture ownership, even if old controller work
        // existed. Canonical stop must not erase saved configuration.
        controller.stop();
        Ok(())
    }

    pub(crate) fn detach(&mut self, controller: &mut impl Controller, generation: u64) {
        if self.current != Some(generation) { return; }
        self.current = None;
        self.focused_tune = false;
        self.prompt = None;
        controller.stop();
    }

    // Call on actual focus/page/minimize/close/disconnect changes; the owner
    // must derive focus eligibility. Child "focused=true" alone cannot permit.
    pub(crate) fn focus(&mut self, controller: &mut impl Controller, generation: u64, eligible: bool) {
        if self.current != Some(generation) { return; }
        if !eligible && self.focused_tune {
            self.prompt = None;
            controller.stop();
        }
        self.focused_tune = eligible;
    }

    pub(crate) fn dispatch(&mut self, controller: &mut impl Controller,
        generation: u64, sequence: u64, expected_draft: u64, now: Instant, action: Action,
    ) -> Result<Outcome> {
        if self.current != Some(generation) { return Err(Refusal::NotCurrentView); }
        if sequence <= self.high_sequence { return Err(Refusal::StaleRequest); }
        // Even a refused request cannot be replayed after conditions change.
        self.high_sequence = sequence;
        if !self.focused_tune { return Err(Refusal::UnauthorizedView); }
        // Any new intent consumes an outstanding confirmation; do so before
        // draft, route, validation, eligibility and persistence checks.
        let pending = self.prompt.take();
        if action == Action::Cancel {
            controller.stop();
            return Ok(Outcome::Done);
        }
        if expected_draft != controller.draft_revision() { return Err(Refusal::StaleDraft); }
        match action {
            Action::StartVerifiedPreview => controller.start_verified_preview()?,
            Action::Capture(stage) => controller.capture(stage)?,
            Action::Fit => controller.fit()?,
            Action::StartHoldout => controller.start_holdout()?,
            Action::AdvanceHoldout => controller.advance_holdout()?,
            Action::CheckSupport => controller.check_support()?,
            Action::RequestApply => {
                let evidence = controller.eligible_for_apply()
                    .filter(|e| e.draft == expected_draft).ok_or(Refusal::NoProof)?;
                self.prompt = Some(Prompt { request: sequence, evidence, when: now });
                return Ok(Outcome::Confirm { request: sequence });
            }
            Action::ConfirmApply { request } => {
                let prompt = pending.filter(|p| p.request == request &&
                    now.checked_duration_since(p.when).is_some_and(|age| age < CONFIRM_WINDOW))
                    .ok_or(Refusal::NoConsent)?;
                if prompt.evidence.draft != expected_draft ||
                    controller.eligible_for_apply() != Some(prompt.evidence) {
                    return Err(Refusal::NoProof);
                }
                controller.apply(prompt.evidence)?;
            }
            Action::Cancel => unreachable!("cancel handled without consulting stale draft"),
        }
        Ok(Outcome::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        live: bool, captured: usize, frozen: bool, phase: usize, draft: u64, source: u64,
        result: Option<ApplyEvidence>, display: u64, stops: usize, writes: usize,
        attempts: usize, deny_write: bool, practice: bool,
    }
    impl Controller for Fake {
        fn draft_revision(&self) -> u64 { self.draft }
        fn stop(&mut self) { self.stops += 1; self.live = false; self.frozen = false; self.result = None; }
        fn start_verified_preview(&mut self) -> Result<()> {
            if self.practice || self.live || self.frozen { return Err(Refusal::Controller); }
            self.live = true; self.captured = 0;
            Ok(())
        }
        fn capture(&mut self, stage: Stage) -> Result<()> {
            if !self.live || stage.index() != self.captured { return Err(Refusal::Controller); }
            self.captured += 1;
            Ok(())
        }
        fn fit(&mut self) -> Result<()> {
            if self.captured != 4 || !self.live { return Err(Refusal::Controller); }
            self.draft += 1;
            Ok(())
        }
        fn start_holdout(&mut self) -> Result<()> {
            if !self.live || self.captured != 4 || self.draft == 0 { return Err(Refusal::Controller); }
            self.live = false; self.frozen = true; self.phase = 0;
            Ok(())
        }
        fn advance_holdout(&mut self) -> Result<()> {
            if !self.frozen || self.phase == 4 { return Err(Refusal::Controller); }
            self.phase += 1;
            Ok(())
        }
        fn check_support(&mut self) -> Result<()> {
            self.eligible_for_apply().map(|_| ()).ok_or(Refusal::NoProof)
        }
        fn eligible_for_apply(&self) -> Option<ApplyEvidence> {
            self.result.filter(|e| !self.practice && self.frozen && self.phase == 4 && e.draft == self.draft &&
                e.source == self.source && e.display == self.display)
        }
        fn apply(&mut self, exact: ApplyEvidence) -> Result<()> {
            self.attempts += 1;
            if self.eligible_for_apply() != Some(exact) || self.deny_write { return Err(Refusal::Controller); }
            self.writes += 1; self.result = None;
            Ok(())
        }
    }
    fn ready() -> (TuneOwner, Fake, Instant) {
        let mut r = TuneOwner::default();
        let mut b = Fake::default();
        let t = Instant::now();
        r.attach(&mut b, 1).unwrap(); r.focus(&mut b, 1, true);
        for (i, a) in [Action::StartVerifiedPreview, Action::Capture(Stage::Sit),
            Action::Capture(Stage::Lean), Action::Capture(Stage::Away), Action::Capture(Stage::Return),
            Action::Fit, Action::StartHoldout].into_iter().enumerate() {
            assert_eq!(r.dispatch(&mut b, 1, i as u64 + 1, if i == 6 { 1 } else { 0 }, t, a), Ok(Outcome::Done));
        }
        (r, b, t)
    }
    fn earned(b: &mut Fake) {
        // Fake-only simulation of elapsed live phases and verified result.
        for _ in 0..4 { b.advance_holdout().unwrap(); }
        b.result = Some(ApplyEvidence { draft: b.draft, source: b.source, holdout: 9, display: b.display });
    }

    #[test]
    fn complete_frozen_owner_pipeline_and_duplicate_click() {
        let (mut r, mut b, t) = ready();
        assert_eq!(r.dispatch(&mut b, 1, 8, 1, t, Action::RequestApply), Err(Refusal::NoProof));
        earned(&mut b);
        assert_eq!(r.dispatch(&mut b, 1, 9, 1, t, Action::RequestApply), Ok(Outcome::Confirm { request: 9 }));
        assert_eq!(r.dispatch(&mut b, 1, 10, 1, t, Action::ConfirmApply { request: 9 }), Ok(Outcome::Done));
        assert_eq!(r.dispatch(&mut b, 1, 10, 1, t, Action::ConfirmApply { request: 9 }), Err(Refusal::StaleRequest));
        assert_eq!(b.writes, 1);
    }

    #[test]
    fn every_owner_evidence_change_rejects_before_writer() {
        for change in 0..4 {
            let (mut r, mut b, t) = ready(); earned(&mut b);
            r.dispatch(&mut b, 1, 8, 1, t, Action::RequestApply).unwrap();
            match change {
                0 => b.source += 1, 1 => b.display += 1, 2 => b.result.as_mut().unwrap().holdout += 1,
                _ => b.draft += 1,
            }
            let draft = b.draft;
            assert_eq!(r.dispatch(&mut b, 1, 9, draft, t, Action::ConfirmApply { request: 8 }), Err(Refusal::NoProof));
            assert_eq!(b.attempts, 0);
        }
    }

    #[test]
    fn failed_cas_and_expired_prompt_require_reconfirmation() {
        let (mut r, mut b, t) = ready(); earned(&mut b);
        r.dispatch(&mut b, 1, 8, 1, t, Action::RequestApply).unwrap();
        assert_eq!(r.dispatch(&mut b, 1, 9, 1, t + CONFIRM_WINDOW, Action::ConfirmApply { request: 8 }), Err(Refusal::NoConsent));
        r.dispatch(&mut b, 1, 10, 1, t, Action::RequestApply).unwrap();
        b.deny_write = true;
        assert_eq!(r.dispatch(&mut b, 1, 11, 1, t, Action::ConfirmApply { request: 10 }), Err(Refusal::Controller));
        b.deny_write = false;
        assert_eq!(r.dispatch(&mut b, 1, 12, 1, t, Action::ConfirmApply { request: 10 }), Err(Refusal::NoConsent));
        assert_eq!(b.attempts, 1);
        r.dispatch(&mut b, 1, 13, 1, t, Action::RequestApply).unwrap();
        assert_eq!(r.dispatch(&mut b, 1, 14, 1, t, Action::ConfirmApply { request: 13 }), Ok(Outcome::Done));
        assert_eq!(b.writes, 1);
    }

    #[test]
    fn advance_handles_only_current_owner_holdout() {
        let (mut r, mut b, t) = ready();
        for i in 8..12 {
            assert_eq!(r.dispatch(&mut b, 1, i, 1, t, Action::AdvanceHoldout), Ok(Outcome::Done));
        }
        assert_eq!(b.phase, 4);
        assert_eq!(r.dispatch(&mut b, 1, 12, 1, t, Action::AdvanceHoldout), Err(Refusal::Controller));
        assert_eq!(r.dispatch(&mut b, 1, 13, 1, t, Action::RequestApply), Err(Refusal::NoProof));
    }

    #[test]
    fn focus_loss_and_process_eof_cannot_be_replayed() {
        let (mut r, mut b, t) = ready(); earned(&mut b);
        r.dispatch(&mut b, 1, 8, 1, t, Action::RequestApply).unwrap();
        r.focus(&mut b, 1, false);
        assert!(!b.frozen && b.result.is_none());
        assert_eq!(r.dispatch(&mut b, 1, 9, 1, t, Action::ConfirmApply { request: 8 }), Err(Refusal::UnauthorizedView));
        r.focus(&mut b, 1, true);
        assert_eq!(r.dispatch(&mut b, 1, 9, 1, t, Action::ConfirmApply { request: 8 }), Err(Refusal::StaleRequest));
        assert_eq!(r.attach(&mut b, 2), Err(Refusal::NotCurrentView));
        r.detach(&mut b, 1);
        assert_eq!(r.attach(&mut b, 1), Err(Refusal::NotCurrentView));
        r.attach(&mut b, 2).unwrap();
        r.focus(&mut b, 1, true);
        assert_eq!(r.dispatch(&mut b, 2, 1, 1, t, Action::StartVerifiedPreview), Err(Refusal::UnauthorizedView));
        assert_eq!(r.dispatch(&mut b, 1, 100, 1, t, Action::ConfirmApply { request: 8 }), Err(Refusal::NotCurrentView));
        assert_eq!(b.attempts, 0);
    }

    #[test]
    fn practice_and_stale_draft_cannot_start_capture_and_cancel_is_always_available() {
        let (mut r, mut b, t) = ready(); earned(&mut b); b.practice = true;
        assert_eq!(r.dispatch(&mut b, 1, 8, 1, t, Action::RequestApply), Err(Refusal::NoProof));
        assert_eq!(r.dispatch(&mut b, 1, 9, 0, t, Action::Capture(Stage::Away)), Err(Refusal::StaleDraft));
        assert_eq!(r.dispatch(&mut b, 1, 10, 0, t, Action::Cancel), Ok(Outcome::Done));
        assert_eq!(r.dispatch(&mut b, 1, 11, 1, t, Action::StartVerifiedPreview), Err(Refusal::Controller));
        assert_eq!(b.writes, 0);
    }
}

#[cfg(any(windows, test))]
pub(crate) mod canonical {
    use super::{ApplyEvidence, Controller, Refusal, Result, Stage};
    use crate::{
        native::{self, LearnedDisplayRoute, Paths},
        tuning::Tuning,
        tuning_model::Draft,
        validation::Source,
    };
    use eframe::egui;
    use std::time::Instant;

    // Origin events are generated only by Desktop. Increment owner_scope when
    // foreground/selection, profile source, maintenance, monitor or topology
    // changes; reroute/lost/replaced events can never restore an old value.
    pub(crate) struct Context<'a> {
        pub paths: &'a Paths,
        pub repaint: &'a egui::Context,
        pub source: &'a Source,
        pub saved_profile: Option<&'a str>,
        pub display: Option<&'a LearnedDisplayRoute>,
        pub owner_scope: u64,
        pub draft_revision: u64,
        // True only if normal monitoring is stopped (not paused), setup
        // closed, camera idle, no replay/practice, and package/route verified.
        pub ready: bool,
        pub now: Instant,
    }

    #[derive(Clone)]
    struct Scope {
        source: Source,
        display: Option<LearnedDisplayRoute>,
        owner_scope: u64,
    }
    impl Scope {
        fn matches(&self, c: &Context<'_>) -> bool {
            self.source == *c.source && self.display.as_ref() == c.display &&
                self.owner_scope == c.owner_scope
        }
    }
    struct Run { scope: Scope, draft: Draft, draft_revision: u64, ordinal: u64 }

    #[derive(Default)]
    pub(crate) struct CanonicalState {
        preview: Option<Scope>,
        holdout: Option<Run>,
        ordinal: u64,
    }

    pub(crate) struct Backend<'a> {
        tuning: &'a mut Tuning,
        state: &'a mut CanonicalState,
        c: Context<'a>,
        // Canonical apply already wrote through CAS. Return only on owner stack;
        // Desktop must update source/locked-field settings exactly as before.
        saved_result: Option<String>,
    }

    impl<'a> Backend<'a> {
        pub(crate) fn new(tuning: &'a mut Tuning, state: &'a mut CanonicalState,
                          c: Context<'a>) -> Self {
            let mut this=Self { tuning, state, c, saved_result: None };
            if this.state.preview.as_ref().is_some_and(|prev|
                !prev.matches(&this.c) || !this.owner_ready() || !this.profile_current()) {
                this.stop();
            } else if this.state.holdout.is_some() && this.current_run().is_none() {
                this.stop();
            }
            this
        }
        pub(crate) fn take_saved_result(&mut self) -> Option<String> { self.saved_result.take() }

        fn owner_ready(&self) -> bool {
            self.c.ready && self.c.owner_scope != 0 && self.c.source.concrete() &&
                self.c.source.verified.is_some() && !self.tuning.fixture_view &&
                !native::simulation_active()
        }

        fn profile_current(&self) -> bool {
            self.tuning.based_on(self.c.saved_profile) &&
                native::read(&self.c.paths.profile, 8192).is_ok_and(|bytes|
                    bytes.as_deref() == self.c.saved_profile.map(str::as_bytes))
        }

        fn current_run(&self) -> Option<&Run> {
            self.state.holdout.as_ref().filter(|r| r.scope.matches(&self.c) &&
                self.owner_ready() && self.profile_current() &&
                r.draft_revision == self.c.draft_revision && self.tuning.draft.as_ref() == Some(&r.draft))
        }

        fn new_scope(&self) -> Scope {
            Scope { source: self.c.source.clone(), display: self.c.display.cloned(),
                owner_scope: self.c.owner_scope }
        }

        fn live_preview(&self) -> bool {
            self.owner_ready() && self.profile_current() &&
                self.state.preview.as_ref().is_some_and(|s| s.matches(&self.c)) &&
                self.tuning.learned_capture_bound(self.c.source) && self.tuning.ready_to_freeze()
        }

        fn checked_live_review(&self) -> bool {
            self.current_run().is_some_and(|r| !self.tuning.has_live() &&
                self.tuning.validation.can_confirm_learned(&r.draft, self.c.source))
        }
    }

    impl Controller for Backend<'_> {
        fn draft_revision(&self) -> u64 { self.c.draft_revision }
        fn stop(&mut self) {
            self.state.preview = None;
            self.state.holdout = None;
            self.tuning.stop();
            // A completed report can remain readable; cannot acquire a new
            // ticket without an owner-associated run after cancellation.
            self.tuning.validation.clear_learned_confirmation();
        }

        fn start_verified_preview(&mut self) -> Result<()> {
            if !self.owner_ready() || !self.profile_current() || self.tuning.has_live() ||
                self.tuning.validation.active() || native::retiring() {
                return Err(Refusal::Controller);
            }
            self.state.holdout = None;
            self.tuning.start_verified(self.c.paths, self.c.source, self.c.repaint)
                .map_err(|_| Refusal::Controller)?;
            self.state.preview = Some(self.new_scope());
            Ok(())
        }

        fn capture(&mut self, stage: Stage) -> Result<()> {
            if !self.live_preview() || self.tuning.setup.countdown(self.c.now).is_some() {
                return Err(Refusal::Controller);
            }
            self.tuning.start_capture(stage.index(), self.c.now);
            Ok(())
        }

        fn fit(&mut self) -> Result<()> {
            if !self.live_preview() { return Err(Refusal::Controller); }
            if self.tuning.fit_verified_captures() { Ok(()) } else { Err(Refusal::Controller) }
        }

        fn start_holdout(&mut self) -> Result<()> {
            if !self.live_preview() || self.c.display.is_none() { return Err(Refusal::Controller); }
            let ordinal = self.state.ordinal.checked_add(1).ok_or(Refusal::Controller)?;
            let draft = self.tuning.draft.clone().ok_or(Refusal::Controller)?;
            self.state.holdout = None;
            self.tuning.start_learned_holdout(self.c.paths, self.c.source.clone())
                .map_err(|_| Refusal::Controller)?;
            self.state.preview = None;
            self.state.ordinal = ordinal;
            self.state.holdout = Some(Run { scope: self.new_scope(), draft,
                draft_revision: self.c.draft_revision, ordinal });
            Ok(())
        }

        fn advance_holdout(&mut self) -> Result<()> {
            if self.current_run().is_none() || !self.tuning.validation.learned_mode() {
                return Err(Refusal::Controller);
            }
            self.tuning.validation.advance().map_err(|_| Refusal::Controller)
        }

        fn check_support(&mut self) -> Result<()> {
            if !self.checked_live_review() { return Err(Refusal::NoProof); }
            let route = self.c.display.ok_or(Refusal::NoProof)?;
            self.tuning.check_learned_support(self.c.paths, self.c.source, route)
                .map_err(|_| Refusal::NoProof)
        }

        fn eligible_for_apply(&self) -> Option<ApplyEvidence> {
            if !self.checked_live_review() { return None; }
            let run = self.current_run()?;
            let route = self.c.display?;
            let accepted = self.tuning.validation.learned_selection(route)?;
            if route.capture().ok().as_ref() != Some(&accepted) { return None; }
            Some(ApplyEvidence { draft: run.draft_revision, source: run.scope.owner_scope,
                display: run.scope.owner_scope, holdout: run.ordinal })
        }

        fn apply(&mut self, exact: ApplyEvidence) -> Result<()> {
            self.tuning.validation.clear_learned_confirmation();
            if self.eligible_for_apply() != Some(exact) { return Err(Refusal::NoProof); }
            let route = self.c.display.ok_or(Refusal::NoProof)?;
            let draft = self.tuning.draft.as_ref().ok_or(Refusal::StaleDraft)?;
            if !self.tuning.validation.confirm_learned(draft, self.c.source) { return Err(Refusal::NoProof); }
            let result = self.tuning.apply_learned(self.c.paths, self.c.source, route)
                .map_err(|_| Refusal::Controller)?;
            self.saved_result = Some(result);
            self.state.holdout = None;
            Ok(())
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::tuning::tune_owner::TuneOwner;

        #[test]
        fn canonical_stale_disk_and_completed_historical_holdout_cannot_apply() {
            let folder = tempfile::tempdir().unwrap();
            let paths = Paths::new(folder.path().join("must-not-launch"), folder.path().to_owned(), true);
            let ctx = egui::Context::default();
            let source = Source { port: "COM9".into(), verified: Some(("esp32s3".into(), "0.2.0-alpha.13".into())) };
            let display = LearnedDisplayRoute::Display("fixture-screen".into());
            let scope = || Scope { source: source.clone(), display: Some(display.clone()), owner_scope: 7 };
            let mut t = Tuning::default();
            t.load(&paths).unwrap();
            let (frozen, score, draft) = crate::posture_holdout::tests::learned_profile_fixture();
            t.draft = Some(draft.clone());
            t.validation = crate::validation::Validation::fixture_learned_review(
                frozen, score, draft.clone(), source.clone(), true,
            );
            assert!(t.validation.can_confirm_learned(&draft, &source));
            let mut state = CanonicalState::default();
            let make = |rev| Context { paths: &paths, repaint: &ctx, source: &source,
                saved_profile: None, display: Some(&display), owner_scope: 7,
                draft_revision: rev, ready: true, now: Instant::now() };
            {
                let b = Backend::new(&mut t, &mut state, make(3));
                assert!(!b.checked_live_review(), "historical result is not an owner-run result");
            }
            state.holdout = Some(Run { scope: scope(), draft: draft.clone(), draft_revision: 3, ordinal: 1 });
            {
                let b = Backend::new(&mut t, &mut state, make(3));
                assert!(b.checked_live_review());
                // Actual fixture records have not earned a canonical native route capability.
                assert!(b.eligible_for_apply().is_none());
            }
            {
                let mut b = Backend::new(&mut t, &mut state, make(4));
                assert!(b.state.holdout.is_none(), "draft revision clears owner association");
                assert_eq!(b.apply(ApplyEvidence { draft: 3, source: 7, holdout: 1, display: 7 }), Err(Refusal::NoProof));
                assert!(b.take_saved_result().is_none());
            }
            state.holdout = Some(Run { scope: scope(), draft, draft_revision: 3, ordinal: 2 });
            std::fs::write(&paths.profile, b"# concurrent update\n").unwrap();
            let mut b = Backend::new(&mut t, &mut state, make(3));
            let mut gate = TuneOwner::default();
            assert!(b.state.holdout.is_none());
            assert_eq!(b.start_verified_preview(), Err(Refusal::Controller));
            gate.attach(&mut b, 1).unwrap();
            assert_eq!(std::fs::read(&paths.profile).unwrap(), b"# concurrent update\n");
        }

        #[test]
        fn canonical_fixture_and_same_port_replacement_are_not_authority() {
            let folder = tempfile::tempdir().unwrap();
            let paths = Paths::new(folder.path().join("must-not-launch"), folder.path().to_owned(), true);
            let ctx = egui::Context::default();
            let initial = Source { port: "COM9".into(), verified: Some(("esp32s3".into(), "v1".into())) };
            let replacement = Source { port: initial.port.clone(), verified: Some(("esp32c3".into(), "v1".into())) };
            let mut tuning = Tuning::default();
            tuning.load(&paths).unwrap();
            tuning.fixture_view = true;
            let mut state = CanonicalState::default();
            let make = |source| Context { paths: &paths, repaint: &ctx, source,
                saved_profile: None, display: None, owner_scope: 1, draft_revision: 1,
                ready: true, now: Instant::now() };
            {
                let mut b = Backend::new(&mut tuning, &mut state, make(&initial));
                assert_eq!(b.start_verified_preview(), Err(Refusal::Controller));
                assert_eq!(b.capture(Stage::Sit), Err(Refusal::Controller));
            }
            tuning.fixture_view = false;
            state.holdout = Some(Run { scope: Scope { source: initial.clone(), display: None, owner_scope: 1 },
                draft: tuning.draft.clone().unwrap(), draft_revision: 1, ordinal: 1 });
            let b = Backend::new(&mut tuning, &mut state, make(&replacement));
            assert!(b.state.holdout.is_none());
            assert!(b.eligible_for_apply().is_none());
            assert!(!paths.profile.exists());
        }
    }
}
