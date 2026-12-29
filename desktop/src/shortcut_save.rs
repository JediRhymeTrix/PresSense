//! Owner-only shortcut save contract. A replacement registration stays
//! inert while staging; until commit all active bindings remain untouched.
use super::{check_preferences_revision, native, shortcut_settings_view::Edit, Preferences, ProfileEdit};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Target {
    pub(super) input_epoch: u64,
    pub(super) bindings: BTreeMap<String, String>,
}

pub(super) struct Prepared {
    pub(super) next: Preferences,
    pub(super) target: Target,
    file: Option<native::StagedFile>,
    paths: native::Paths,
    saved: Preferences,
    profile: Option<String>,
}

pub(super) trait Candidate {
    fn target(&self) -> &Target;
    fn available(&self) -> bool;

    /// No fallible OS admission here: the new inactive registration was
    /// acquired by the owner earlier. Publish this binding and retire only
    /// its replaced token. Failed saves instead drop the inert candidate.
    fn activate(self) -> bool;
}

#[allow(dead_code)] // Awaiting native registrar admission; no renderer dispatch.
impl Prepared {
    pub(super) fn new(
        paths: &native::Paths, saved: &Preferences, profile: Option<&str>,
        inputs: &crate::inputs::Targets, input_epoch: u64, edit: Edit, hdr_epoch: Option<u64>,
    ) -> Result<Self, String> {
        let mut next = saved.clone();
        next.shortcuts = edit.apply(&saved.shortcuts)?;
        let mut bindings = crate::inputs::bindings(&next.shortcuts, inputs);
        crate::shortcuts::without_dormant_hdr(&mut bindings, hdr_epoch.is_some());
        crate::shortcuts::validate(&bindings)?;
        let target = Target { input_epoch, bindings };
        let file = if next == *saved { None } else {
            let bytes = serde_json::to_vec_pretty(&next).map_err(|error| error.to_string())?;
            if bytes.len() > 4096 { return Err("Settings exceed the size limit.".into()); }
            Some(native::stage_file(&paths.prefs, &bytes)?)
        };
        Ok(Self { next, target, file, paths: paths.clone(), saved: saved.clone(), profile: profile.map(str::to_owned) })
    }

    pub(super) fn needs_reservation(&self) -> bool { self.file.is_some() }

    pub(super) fn commit<C: Candidate>(
        self,
        current_inputs: u64,
        candidate: Option<C>,
        allowed: impl FnOnce() -> bool,
    ) -> Result<(Preferences, bool), String> {
        self.finish(current_inputs, candidate, allowed, native::StagedFile::commit)
    }

    fn finish<C: Candidate>(
        self,
        current_inputs: u64,
        candidate: Option<C>,
        allowed: impl FnOnce() -> bool,
        persist: impl FnOnce(native::StagedFile) -> Result<(), String>,
    ) -> Result<(Preferences, bool), String> {
        // Hold the cooperative profile lock only for revision recheck and
        // the final atomic replace. Neither fsync nor native registration runs here.
        let _writer = native::profile_writer(&self.paths)?;
        check_preferences_revision(&self.paths.prefs, &self.saved)?;
        ProfileEdit { draft: "", expected: self.profile.as_deref() }.check_revision(&self.paths.profile)?;
        if self.target.input_epoch != current_inputs || self.file.is_some() != candidate.is_some()
            || candidate.as_ref().is_some_and(|candidate| !candidate.available() || candidate.target() != &self.target)
        {
            return Err("The shortcut registration could not be prepared.".into());
        }
        if !allowed() || candidate.as_ref().is_some_and(|candidate| !candidate.available()) {
            return Err("Settings not saved. Open PresSense and try again.".into());
        }
        let applied = if let (Some(file), Some(candidate)) = (self.file, candidate) {
            persist(file)?;
            candidate.activate()
        } else { true };
        Ok((self.next, applied))
    }
}

struct LiveCandidate {
    reservation: crate::shortcuts::ScopedRegistration,
    target: Target,
}

impl Candidate for LiveCandidate {
    fn target(&self) -> &Target { &self.target }
    fn available(&self) -> bool { self.reservation.available() }
    fn activate(self) -> bool { self.reservation.activate() }
}

// A first binding starts an empty registrar on the staging worker. A failed
// or revoked save drops it without joining on the owner callback.
pub(super) struct Started(Option<crate::shortcuts::Shortcuts>);

impl Drop for Started {
    fn drop(&mut self) {
        if let Some(registrar) = self.0.take() { registrar.retire_unpublished(); }
    }
}

pub(super) struct Admission {
    paths: native::Paths,
    prefs: Preferences,
    profile: Option<String>,
    inputs: crate::inputs::Targets,
    input_epoch: u64,
    hdr_epoch: Option<u64>,
    hdr_registered: bool,
    previous: Option<u64>,
    registrar: Option<crate::shortcuts::Registrar>,
    context: eframe::egui::Context,
    output: std::sync::mpsc::Sender<crate::platform::Action>,
    route: crate::platform::WindowRoute,
}

pub(super) struct Staged {
    file: Prepared,
    expected_actor: Option<u64>,
    hdr_epoch: Option<u64>,
    action: usize,
    candidate: Option<LiveCandidate>,
    started: Started,
}

impl Admission {
    pub(super) fn capture(owner: &super::Desktop, ctx: &eframe::egui::Context) -> Self {
        Self {
            paths: owner.paths.clone(), prefs: owner.saved_prefs.clone(), profile: owner.profile_source.clone(),
            inputs: owner.input_targets.clone(), input_epoch: owner.input_epoch,
            hdr_epoch: owner.hdr_hotkey_epoch(),
            hdr_registered: owner.scoped_shortcut_mask() & (1 << crate::shortcuts::HDR) != 0,
            previous: owner.registered_keys.as_ref().map(crate::shortcuts::Shortcuts::registrar_id),
            registrar: owner.registered_keys.as_ref().map(crate::shortcuts::Shortcuts::registrar_handle),
            context: owner.worker_context(ctx), output: owner.action_tx.clone(), route: owner.window_route.clone(),
        }
    }

    pub(super) fn stage(self, edit: Edit, until: std::time::Instant, stop: &std::sync::atomic::AtomicBool) -> Result<Staged, String> {
        use std::sync::atomic::Ordering;
        let allow_work = || !stop.load(Ordering::Acquire) && std::time::Instant::now() < until;
        let effective = self.hdr_epoch.filter(|_| self.hdr_registered || edit.index() == crate::shortcuts::HDR);
        let file = Prepared::new(&self.paths, &self.prefs, self.profile.as_deref(), &self.inputs, self.input_epoch, edit, effective)?;
        let mut started = Started(None);
        let candidate = if file.needs_reservation() {
            if !allow_work() { return Err("Shortcut check expired.".into()); }
            let handle = match self.registrar {
                Some(current) => current,
                None => {
                    // If logical shortcuts already existed but registration
                    // failed, don't silently replace or omit unrelated keys.
                    let mut previous = crate::inputs::bindings(&self.prefs.shortcuts, &self.inputs);
                    crate::shortcuts::without_dormant_hdr(&mut previous, self.hdr_registered);
                    if previous.values().any(|entry| !entry.trim().is_empty()) {
                        return Err("Existing shortcuts need to be restored in standard PresSense Settings.".into());
                    }
                    let registrar = crate::shortcuts::Shortcuts::start_empty(&self.context, self.output, self.route, until, self.hdr_epoch)?;
                    let handle = registrar.registrar_handle();
                    started.0 = Some(registrar);
                    handle
                }
            };
            if !allow_work() { return Err("Shortcut check expired.".into()); }
            let mut reservation = handle.reserve(edit.index(), &file.target.bindings)?;
            reservation.wait(until)?;
            if !allow_work() { return Err("Shortcut check expired.".into()); }
            Some(LiveCandidate { reservation, target: file.target.clone() })
        } else { None };
        Ok(Staged { file, expected_actor: self.previous, hdr_epoch: self.hdr_epoch, action: edit.index(), candidate, started })
    }
}

impl Staged {
    pub(super) fn commit(
        mut self, owner: &mut super::Desktop, allowed: impl FnOnce() -> bool,
    ) -> Result<bool, String> {
        if owner.registered_keys.as_ref().map(crate::shortcuts::Shortcuts::registrar_id) != self.expected_actor
            || owner.hdr_hotkey_epoch() != self.hdr_epoch {
            return Err("Shortcuts changed. Try again.".into());
        }
        let bindings = self.file.target.bindings.clone();
        let changed = self.file.needs_reservation();
        let (next, active) = self.file.commit(owner.input_epoch, self.candidate, allowed)?;
        if changed {
            if active {
                if let Some(started) = self.started.0.take() { owner.registered_keys = Some(started); }
                owner.active_keys = bindings;
                owner.shortcut_epoch = owner.input_epoch;
                owner.hdr_registered_epoch = self.hdr_epoch;
            }
            owner.shortcut_draft.clone_from(&next.shortcuts);
            owner.prefs.shortcuts.clone_from(&next.shortcuts);
            owner.saved_prefs.shortcuts.clone_from(&next.shortcuts);
            owner.refresh_tray_inputs();
            owner.refresh_tray();
        }
        if changed { return Ok(active); }
        // A disk no-op is valid without a reservation, but it does not prove
        // that an assigned binding is actually active.
        let key = crate::shortcuts::FEATURES[self.action].0;
        let assigned = next.shortcuts.get(key).is_some_and(|value| !value.trim().is_empty());
        Ok(!assigned || owner.scoped_shortcut_mask() & (1 << self.action) != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    struct Fixture<'a> { active: &'a Cell<bool>, target: Target }
    impl Candidate for Fixture<'_> {
        fn target(&self) -> &Target { &self.target }
        fn available(&self) -> bool { true }
        fn activate(self) -> bool { self.active.set(true); true }
    }

    #[test]
    fn shortcut_save_wire_stopped_owner_never_invokes_registrar() {
        use crate::view_settings::{Edit, Request, Revision, ShortcutIssue};
        let root = tempfile::tempdir().unwrap();
        let paths = native::Paths::new("inert".into(), root.path().join("profile"), true);
        let ctx = eframe::egui::Context::default();
        let mut owner = super::super::Desktop::new_inner(&ctx, paths.clone(), std::path::PathBuf::new(), false, false, true);
        owner.split_stopped_fixture = true;
        let edit = serde_json::from_str(r#"{"shortcut":{"action":"monitoring","binding":"Ctrl+Alt+K"}}"#).unwrap();
        let packet = Request { generation: 11, focus_epoch: 5, id: 22,
            expected_revision: owner.scoped_revision(Revision::Preferences), edit };
        let mut wire = Vec::new();
        packet.write(&mut wire).unwrap();
        let verified = Request::read(&wire[..]).unwrap();
        assert_eq!(verified, packet);
        assert!(matches!(verified.edit, Edit::Shortcut(_)));
        assert!(owner.prepare_scoped_settings(verified.edit, verified.expected_revision, &ctx).is_err());
        assert!(owner.registered_keys.is_none() && !paths.prefs.exists());
        assert_eq!(ShortcutIssue::classify("Pause / resume: shortcut is already occupied."), Some(ShortcutIssue::Occupied));
        assert_eq!(ShortcutIssue::classify("Something generic"), None);
    }

    #[test]
    fn shortcut_save_reopening_keeps_saved_but_unregistered_status_and_noop() {
        let root = tempfile::tempdir().unwrap();
        let paths = native::Paths::new("inert".into(), root.path().to_owned(), true);
        let mut prefs = Preferences::default();
        prefs.shortcuts.insert("pause".into(), "Ctrl+Alt+K".into());
        let before = serde_json::to_vec_pretty(&prefs).unwrap();
        std::fs::write(&paths.prefs, &before).unwrap();
        let ctx = eframe::egui::Context::default();
        let mut owner = super::super::Desktop::new_inner(&ctx, paths.clone(), std::path::PathBuf::new(), false, false, true);
        assert!(owner.registered_keys.is_none());
        let wire = serde_json::to_value(crate::app::shortcut_settings_view::ViewState::from_saved(
            &owner.saved_prefs.shortcuts, owner.scoped_shortcut_mask())).unwrap();
        assert_eq!(wire["assigned"][0], "Ctrl+Alt+K");
        assert_eq!(wire["registered"], 0);
        let edit = serde_json::from_str(r#"{"action":"monitoring","binding":"Ctrl+Alt+K"}"#).unwrap();
        let file = Prepared::new(&paths, &owner.saved_prefs, None, &owner.input_targets, owner.input_epoch, edit, None).unwrap();
        assert!(!file.needs_reservation());
        let stage = Staged { file, expected_actor: None, hdr_epoch: None, action: 0, candidate: None, started: Started(None) };
        assert!(!stage.commit(&mut owner, || true).unwrap());
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), before);
    }

    #[test]
    fn shortcut_save_rolls_back_on_failed_admission_failed_write_and_lost_focus() {
        let root = tempfile::tempdir().unwrap();
        let paths = native::Paths::new("inert".into(), root.path().to_owned(), true);
        let saved = Preferences::default();
        let body = serde_json::to_vec_pretty(&saved).unwrap();
        std::fs::write(&paths.prefs, &body).unwrap();
        let activated = Cell::new(false);
        let edit = || serde_json::from_str(r#"{"action":"monitoring","binding":"Ctrl+Alt+K"}"#).unwrap();
        let inputs = Default::default();
        let stage = || Prepared::new(&paths, &saved, None, &inputs, 8, edit(), None).unwrap();
        let candidate = |stage: &Prepared| Fixture { active: &activated, target: stage.target.clone() };
        assert!(stage().commit::<Fixture<'_>>(8, None, || true).is_err());
        let off_focus = stage();
        let prepared = candidate(&off_focus);
        assert!(off_focus.commit(8, Some(prepared), || false).is_err());
        let write_fails = stage();
        let prepared = candidate(&write_fails);
        assert!(write_fails.finish(8, Some(prepared), || true, |_| Err("fixture rejected replace".into())).is_err());
        let stale_inputs = stage();
        let prepared = candidate(&stale_inputs);
        assert!(stale_inputs.commit(9, Some(prepared), || true).is_err());
        let wrong_target = stage();
        let mut unrelated = candidate(&wrong_target);
        unrelated.target.bindings.clear();
        assert!(wrong_target.commit(8, Some(unrelated), || true).is_err());
        assert!(!activated.get());
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), body);
        let outdated = stage();
        let replacement = stage();
        let prepared = candidate(&replacement);
        let (next, active) = replacement.commit(8, Some(prepared), || true).unwrap();
        assert!(active);
        assert!(activated.get());
        assert!(super::super::local_preferences(&paths.prefs).unwrap() == next);
        assert_eq!(next.shortcuts["pause"], "Ctrl+Alt+K");
        assert!(!paths.profile.exists());
        let after_save = std::fs::read(&paths.prefs).unwrap();
        let same = || Prepared::new(&paths, &next, None, &inputs, 8, edit(), None).unwrap();
        assert!(same().commit::<Fixture<'_>>(8, None, || true).is_ok());
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), after_save);
        let no_op = same();
        let mut external = next.clone();
        external.start_at_login = !external.start_at_login;
        let external_bytes = serde_json::to_vec_pretty(&external).unwrap();
        std::fs::write(&paths.prefs, &external_bytes).unwrap();
        assert!(no_op.commit::<Fixture<'_>>(8, None, || true).is_err());
        let wrong_revision = candidate(&outdated);
        assert!(outdated.commit(8, Some(wrong_revision), || true).is_err());
        assert_eq!(std::fs::read(&paths.prefs).unwrap(), external_bytes);
    }
}
