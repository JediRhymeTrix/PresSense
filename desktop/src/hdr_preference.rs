//! Serialized, process-local ownership of the Windows HDR format preference.
use std::collections::BTreeSet;
#[cfg(test)]
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Preference { Hdr10 = 1, DolbyVision = 2 }

impl Preference {
    pub(crate) fn from_wire(value: u32) -> Option<Self> {
        match value { 1 => Some(Self::Hdr10), 2 => Some(Self::DolbyVision), _ => None }
    }

    pub(crate) fn label(self) -> &'static str {
        match self { Self::Hdr10 => "HDR10", Self::DolbyVision => "Dolby Vision" }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Observation {
    pub(crate) preference: Preference,
    pub(crate) route: (u32, i32, u32),
}

pub(crate) trait Display {
    fn observe(&mut self, display: &str) -> Option<Observation>;
    fn change(&mut self, display: &str, before: &Observation, desired: Preference, reason: Reason) -> bool;
    fn withdrawn_before_write(&self) -> bool { false }
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rule {
    pub(crate) enabled: bool,
    pub(crate) executable: String,
    pub(crate) display: String,
    pub(crate) preference: Preference,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) enum Content {
    #[default]
    Unknown,
    Idle,
    Playing,
    Pending,
    Held,
    Released,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[allow(dead_code)]
pub(crate) enum PlaybackSource {
    NotBuilt, Inactive, Listening, PermissionDenied, SessionBlocked, Unavailable, Lost,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Reason {
    Baseline,
    Application,
    Playback,
    PlaybackPending,
    PlaybackHeld,
    Manual,
    External,
    Unknown,
    Unavailable,
    WriteUnverified,
}

impl Reason {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Baseline => "Following Windows",
            Self::Application => "App rule",
            Self::Playback => "Matching playback",
            Self::PlaybackPending => "Dolby Vision detected. Using selected displays while the playback display is unknown.",
            Self::PlaybackHeld => "Holding Dolby Vision until the player closes or you override it",
            Self::Manual => "Manual override. Choose Follow automation to resume app rules and playback matching.",
            Self::External => "Changed outside PresSense. Choose Follow automation to resume.",
            Self::Unknown => "Waiting for a reliable reading",
            Self::Unavailable => "Display or HDR preference unavailable",
            Self::WriteUnverified => "Change could not be verified. Choose Follow automation after checking the display.",
        }
    }
}

#[derive(Clone)]
struct Ownership {
    baseline: Preference,
    expected: Observation,
    reason: Reason,
}

#[derive(Clone, Default)]
pub(crate) struct Policy {
    owned: Option<Ownership>,
    manual: Option<Preference>,
    blocked: Option<Reason>,
}

impl Policy {
    pub(crate) fn follow(&mut self) {
        self.manual = None;
        self.blocked = None;
    }

    pub(crate) fn manual(&mut self, preference: Preference) {
        self.manual = Some(preference);
        self.blocked = None;
    }

    pub(crate) fn toggle_manual(&mut self, id: &str, display: &mut impl Display) -> Reason {
        if let Some(reason) = self.blocked { return reason; }
        let before = match self.validate(id, display) {
            Ok(value) => value,
            Err(reason) => return reason,
        };
        let desired = match before.preference {
            Preference::Hdr10 => Preference::DolbyVision,
            Preference::DolbyVision => Preference::Hdr10,
        };
        let baseline = self.owned.as_ref().map_or(before.preference, |lease| lease.baseline);
        if !display.change(id, &before, desired, Reason::Manual) {
            if display.withdrawn_before_write() {
                return self.owned.as_ref().map_or(Reason::Baseline, |lease| lease.reason);
            }
            self.owned = None;
            self.blocked = Some(Reason::WriteUnverified);
            return Reason::WriteUnverified;
        }
        self.manual = Some(desired);
        self.owned = Some(Ownership { baseline, expected: Observation { preference: desired, ..before }, reason: Reason::Manual });
        Reason::Manual
    }

    pub(crate) fn manual_active(&self) -> bool { self.manual.is_some() }

    pub(crate) fn has_ownership(&self) -> bool { self.owned.is_some() }

    pub(crate) fn has_playback_ownership(&self) -> bool {
        self.owned.as_ref().is_some_and(|lease| matches!(lease.reason, Reason::Playback | Reason::PlaybackPending))
    }

    pub(crate) fn reconcile(
        &mut self, id: &str, enabled: bool, rules: &[Rule], running: Option<&BTreeSet<String>>,
        match_playback: bool, content: Content, display: &mut impl Display,
    ) -> Reason {
        if !enabled {
            self.follow();
            return self.restore(id, display);
        }
        if let Some(reason) = self.blocked { return reason; }
        if let Some(preference) = self.manual {
            return self.apply(id, preference, Reason::Manual, display);
        }
        let mut eligible = rules.iter().filter(|rule| rule.enabled && rule.display == id).peekable();
        if eligible.peek().is_some() && running.is_none() {
            if (content == Content::Released && self.has_playback_ownership())
                || self.owned.as_ref().is_some_and(|held| held.reason == Reason::Manual) {
                return self.restore(id, display);
            }
            return self.check_ownership(id, display).unwrap_or(Reason::Unknown);
        }
        if let Some(rule) = eligible.find(|rule| running.is_some_and(|apps| apps.contains(&rule.executable))) {
            return self.apply(id, rule.preference, Reason::Application, display);
        }
        if match_playback {
            return match content {
                Content::Unknown if self.owned.as_ref().is_some_and(|lease| matches!(lease.reason, Reason::Application | Reason::Manual)) =>
                    self.restore(id, display),
                Content::Unknown => self.check_ownership(id, display).unwrap_or(Reason::Unknown),
                Content::Idle => self.apply(id, Preference::Hdr10, Reason::Playback, display),
                Content::Playing => self.apply(id, Preference::DolbyVision, Reason::Playback, display),
                Content::Pending => self.apply(id, Preference::DolbyVision, Reason::PlaybackPending, display),
                Content::Held if self.has_playback_ownership() =>
                    self.check_ownership(id, display).unwrap_or(Reason::PlaybackHeld),
                Content::Held if self.owned.as_ref().is_some_and(|lease| matches!(lease.reason, Reason::Application | Reason::Manual)) =>
                    self.restore(id, display),
                Content::Held => Reason::Unknown,
                Content::Released => self.restore(id, display),
            };
        }
        self.restore(id, display)
    }

    fn validate(
        &mut self, id: &str, display: &mut impl Display,
    ) -> Result<Observation, Reason> {
        let current = display.observe(id);
        if let Some(lease) = &self.owned {
            if current.as_ref() != Some(&lease.expected) {
                let prior_route = lease.expected.route;
                self.owned = None;
                let reason = match current {
                    Some(ref state) if state.route == prior_route => Reason::External,
                    _ => Reason::Unavailable,
                };
                self.blocked = Some(reason);
                return Err(reason);
            }
        }
        current.ok_or(Reason::Unavailable)
    }

    fn check_ownership(&mut self, id: &str, display: &mut impl Display) -> Option<Reason> {
        self.owned.as_ref()?;
        self.validate(id, display).err()
    }

    fn apply(&mut self, id: &str, desired: Preference, reason: Reason, display: &mut impl Display) -> Reason {
        let current = match self.validate(id, display) {
            Ok(current) => current,
            Err(reason) => return reason,
        };
        let baseline = self.owned.as_ref().map_or(current.preference, |lease| lease.baseline);
        if current.preference != desired && !display.change(id, &current, desired, reason) {
            self.owned = None;
            self.blocked = Some(Reason::WriteUnverified);
            return Reason::WriteUnverified;
        }
        self.owned = Some(Ownership { baseline, expected: Observation { preference: desired, ..current }, reason });
        reason
    }

    fn restore(&mut self, id: &str, display: &mut impl Display) -> Reason {
        if self.owned.is_none() { return Reason::Baseline; }
        let current = match self.validate(id, display) {
            Ok(current) => current,
            Err(reason) => return reason,
        };
        let lease = self.owned.take().expect("validated lease");
        if lease.baseline != current.preference && !display.change(id, &current, lease.baseline, Reason::Baseline) {
            self.blocked = Some(Reason::WriteUnverified);
            return Reason::WriteUnverified;
        }
        Reason::Baseline
    }
}

#[derive(Default)]
#[cfg(test)]
struct Playback {
    active: BTreeMap<(u32, u64, u64), ()>,
    idle_at: Option<std::time::Instant>,
    complete: bool,
}

#[cfg(test)]
impl Playback {
    /// Called only when a provider establishes a complete per-display baseline.
    pub(crate) fn establish(&mut self) { self.complete = true; }

    pub(crate) fn start(&mut self, process: (u32, u64), stream: u64) {
        if self.active.len() >= 64 {
            self.lose();
            return;
        }
        self.active.insert((process.0, process.1, stream), ());
        self.idle_at = None;
    }

    pub(crate) fn end(&mut self, process: (u32, u64), stream: u64, now: std::time::Instant) {
        if self.active.remove(&(process.0, process.1, stream)).is_some() && self.active.is_empty() {
            self.idle_at = Some(now + std::time::Duration::from_secs(5));
        }
    }

    pub(crate) fn process_exit(&mut self, process: (u32, u64), now: std::time::Instant) {
        let before = self.active.len();
        self.active.retain(|&(pid, birth, _), _| (pid, birth) != process);
        if before != 0 && self.active.is_empty() {
            self.idle_at = Some(now + std::time::Duration::from_secs(5));
        }
    }

    pub(crate) fn lose(&mut self) { *self = Self::default(); }

    pub(crate) fn state(&self, now: std::time::Instant) -> Content {
        if !self.complete { return Content::Unknown; }
        if !self.active.is_empty() || self.idle_at.is_some_and(|due| now < due) {
            return Content::Playing;
        }
        Content::Idle
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Preference::{DolbyVision as Dv, Hdr10 as Hdr};
    struct Fixture { value: Option<Observation>, reads: u32, writes: u32, fail: bool, withdrawn: bool }
    impl Fixture {
        fn new() -> Self { Self { value: Some(Observation { preference: Dv, route: (1, 0, 7) }), reads: 0, writes: 0, fail: false, withdrawn: false } }
    }
    impl Display for Fixture {
        fn observe(&mut self, _: &str) -> Option<Observation> { self.reads += 1; self.value.clone() }
        fn withdrawn_before_write(&self) -> bool { self.withdrawn }
        fn change(&mut self, _: &str, before: &Observation, desired: Preference, _: Reason) -> bool {
            if self.withdrawn { return false; }
            self.writes += 1;
            assert_eq!(self.value.as_ref(), Some(before));
            self.value.as_mut().unwrap().preference = desired;
            !self.fail
        }
    }
    #[test]
    fn hdr_quick_revoked_before_set_preserves_baseline_and_manual_ownership() {
        let (mut p, mut d) = (Policy::default(), Fixture::new());
        assert_eq!(p.toggle_manual("d", &mut d), Reason::Manual);
        d.withdrawn = true;
        assert_eq!(p.toggle_manual("d", &mut d), Reason::Manual);
        assert_eq!(d.writes, 1);
        assert!(p.has_ownership());
        assert!(p.manual_active());
        d.withdrawn = false;
        p.follow();
        assert_eq!(p.reconcile("d", true, &[], None, false, Content::Unknown, &mut d), Reason::Baseline);
        assert_eq!(d.value.as_ref().unwrap().preference, Dv);
        assert_eq!(d.writes, 2);
    }

    fn rule(executable: &str, preference: Preference) -> Rule {
        Rule { enabled: true, executable: executable.into(), display: "d".into(), preference }
    }
    fn apps(x: &[&str]) -> BTreeSet<String> { x.iter().map(|x| x.to_string()).collect() }

    #[test]
    fn disabled_uses_no_display_objects_or_io() {
        let (mut p, mut d) = (Policy::default(), Fixture::new());
        assert_eq!(p.reconcile("d", false, &[rule("a", Hdr)], Some(&apps(&["a"])), true, Content::Idle, &mut d), Reason::Baseline);
        assert_eq!((d.reads, d.writes), (0,0));
    }

    #[test]
    fn first_running_app_beats_media_and_manual_beats_app() {
        let (mut p, mut d) = (Policy::default(), Fixture::new());
        let rules = [rule("a", Hdr), rule("b", Dv)];
        assert_eq!(p.reconcile("d", true, &rules, Some(&apps(&["a","b"])), true, Content::Playing, &mut d), Reason::Application);
        assert_eq!(d.value.as_ref().unwrap().preference, Hdr);
        p.manual(Dv);
        assert_eq!(p.reconcile("d", true, &rules, Some(&apps(&["a"])), true, Content::Idle, &mut d), Reason::Manual);
        p.follow();
        p.reconcile("d", true, &rules, Some(&apps(&["a"])), false, Content::Unknown, &mut d);
        p.reconcile("d", false, &[], None, false, Content::Unknown, &mut d);
        assert_eq!(d.value.unwrap().preference, Dv);
        assert_eq!(d.writes, 4);
    }

    #[test]
    fn lost_process_or_playback_evidence_is_not_idle() {
        let (mut p, mut d) = (Policy::default(), Fixture::new());
        let rules = [rule("a", Hdr)];
        p.reconcile("d", true, &rules, Some(&apps(&["a"])), true, Content::Playing, &mut d);
        assert_eq!(p.reconcile("d", true, &rules, None, true, Content::Playing, &mut d), Reason::Unknown);
        assert_eq!(p.reconcile("d", true, &rules, Some(&apps(&[])), true, Content::Unknown, &mut d), Reason::Baseline);
        assert_eq!(d.writes, 2);
    }

    #[test]
    fn externally_changed_state_stays_paused_until_explicit_resume() {
        let (mut p, mut d) = (Policy::default(), Fixture::new());
        let rules = [rule("a", Hdr)];
        p.reconcile("d", true, &rules, Some(&apps(&["a"])), false, Content::Unknown, &mut d);
        d.value.as_mut().unwrap().preference = Dv;
        assert_eq!(p.reconcile("d", true, &rules, Some(&apps(&[])), false, Content::Unknown, &mut d), Reason::External);
        assert_eq!(p.reconcile("d", true, &rules, Some(&apps(&["a"])), false, Content::Unknown, &mut d), Reason::External);
        assert_eq!(d.writes, 1);
        p.follow();
        p.reconcile("d", true, &rules, Some(&apps(&["a"])), false, Content::Unknown, &mut d);
        assert_eq!(d.writes, 2);
    }

    #[test]
    fn uncertain_write_is_neither_retried_nor_restored() {
        let (mut p, mut d) = (Policy::default(), Fixture::new());
        d.fail = true;
        p.manual(Hdr);
        assert_eq!(p.reconcile("d", true, &[], None, false, Content::Unknown, &mut d), Reason::WriteUnverified);
        assert_eq!(p.reconcile("d", true, &[], None, false, Content::Unknown, &mut d), Reason::WriteUnverified);
        p.reconcile("d", false, &[], None, false, Content::Unknown, &mut d);
        assert_eq!(d.writes, 1);
    }

    #[test]
    fn topology_change_prevents_restore() {
        let (mut p, mut d) = (Policy::default(), Fixture::new());
        p.manual(Hdr);
        p.reconcile("d", true, &[], None, false, Content::Unknown, &mut d);
        d.value.as_mut().unwrap().route = (1, 0, 9);
        assert_eq!(p.reconcile("d", false, &[], None, false, Content::Unknown, &mut d), Reason::Unavailable);
        assert_eq!(d.writes, 1);
    }

    #[test]
    fn playback_requires_complete_evidence_debounces_and_distinguishes_pid_reuse() {
        let now = std::time::Instant::now();
        let mut p = Playback::default();
        p.start((42, 2), 1);
        assert_eq!(p.state(now), Content::Unknown);
        p.establish();
        p.start((42, 2), 2);
        p.end((42, 2), 1, now);
        p.process_exit((42, 3), now);
        assert_eq!(p.state(now + std::time::Duration::from_secs(10)), Content::Playing);
        p.process_exit((42, 2), now);
        assert_eq!(p.state(now), Content::Playing);
        assert_eq!(p.state(now + std::time::Duration::from_secs(5)), Content::Idle);
        p.lose();
        assert_eq!(p.state(now), Content::Unknown);
    }

    #[test]
    fn input_pressure_and_invalid_request_values_are_safe() {
        let mut p = Playback::default();
        p.establish();
        for i in 0..65 { p.start((42, 1), i); }
        assert_eq!(p.state(std::time::Instant::now()), Content::Unknown);
        assert!(Preference::from_wire(0).is_none());
        assert!(Preference::from_wire(u32::MAX).is_none());
        assert_eq!(Preference::from_wire(2), Some(Dv));
    }

    #[test]
    fn hdr_provisional_releases_on_deadline_even_if_app_census_turns_unknown() {
        let (mut policy, mut display)=(Policy::default(),Fixture::new());
        display.value.as_mut().unwrap().preference=Hdr;
        let rules=[rule("a",Hdr)];
        assert_eq!(policy.reconcile("d",true,&rules,Some(&apps(&[])),true,Content::Pending,&mut display),Reason::PlaybackPending);
        assert_eq!(display.value.as_ref().unwrap().preference,Dv);
        assert_eq!(policy.reconcile("d",true,&rules,None,true,Content::Released,&mut display),Reason::Baseline);
        assert_eq!(display.value.unwrap().preference,Hdr);
        assert_eq!(display.writes,2);
    }

    #[test]
    fn hdr_quick_override_uses_verified_target_and_follow_restores_unknown_baseline() {
        let (mut policy, mut display) = (Policy::default(), Fixture::new());
        assert_eq!(policy.toggle_manual("d", &mut display), Reason::Manual);
        assert!(policy.manual_active());
        assert_eq!(display.value.as_ref().unwrap().preference, Hdr);
        assert_eq!(policy.reconcile("d", true, &[], None, true, Content::Playing, &mut display), Reason::Manual);
        policy.follow();
        assert_eq!(policy.reconcile("d", true, &[rule("other", Hdr)], None, true, Content::Unknown, &mut display), Reason::Baseline);
        assert_eq!(display.value.as_ref().unwrap().preference, Dv);
        assert_eq!(display.writes, 2);
    }

    #[test]
    fn hdr_quick_toggle_never_writes_after_external_value_or_turns_a_failed_verify_into_success() {
        let (mut policy, mut display) = (Policy::default(), Fixture::new());
        assert_eq!(policy.toggle_manual("d", &mut display), Reason::Manual);
        display.value.as_mut().unwrap().preference = Dv;
        assert_eq!(policy.toggle_manual("d", &mut display), Reason::External);
        assert_eq!(display.writes, 1);
        policy.follow();
        display.fail = true;
        assert_eq!(policy.toggle_manual("d", &mut display), Reason::WriteUnverified);
        assert!(!policy.has_ownership());
        assert_eq!(display.writes, 2);
    }
}
