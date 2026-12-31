//! Deterministic S.UAT inputs. This module owns only fictional displays and a
//! logical clock. It never opens a trace, enumerates processes or touches Windows.
use crate::{
    hdr_playback::{Detector, Producer, Vote},
    hdr_preference::{Content, Display, Observation, Preference, Reason},
    hdr_preference_windows::{Availability, DisplayInfo},
};
use eframe::egui;
use std::{collections::BTreeSet, time::{Duration, Instant}};

const IDS: [&str; 2] = [r"\\?\display#suat#oled-a", r"\\?\display#suat#oled-b"];
const APP: &str = r"C:\PresSenseFixtures\Player.exe";
const PLAYER: Producer = Producer { pid: 411, birth: 500 };
#[derive(Clone, Copy, PartialEq, Eq)]
enum App { Stopped, Foreground, Background }
#[derive(Clone, Copy, PartialEq, Eq)]
enum Signal { Start, HintA, HintB, End, Exit, Advance, Lose, Ready }

pub(crate) struct Fixture {
    prefs: [Preference; 2],
    second_hdr: bool,
    app: App,
    running: BTreeSet<String>,
    targets: BTreeSet<String>,
    released: BTreeSet<String>,
    detector: Detector,
    now: Instant,
    sample: u64,
    signal: Signal,
    trace_ready: bool,
    #[cfg(any(test, feature = "developer-webhooks-transport"))]
    events: Vec<crate::developer_event_wire::EventPayload>,
}

impl Default for Fixture {
    fn default() -> Self {
        let mut detector = Detector::default();
        detector.ready();
        Self { prefs: [Preference::Hdr10; 2], second_hdr: true, app: App::Stopped,
            running: BTreeSet::new(), targets: BTreeSet::new(), released: BTreeSet::new(),
            detector, now: Instant::now(), sample: PLAYER.birth, signal: Signal::Start, trace_ready: true,
            #[cfg(any(test, feature = "developer-webhooks-transport"))]
            events: Vec::new(),
        }
    }
}

impl Fixture {
    #[cfg(test)]
    pub(crate) fn already_running(background: bool, initial: Preference) -> Self {
        let mut fixture = Self::default();
        fixture.prefs[0] = initial;
        fixture.set_app(if background { App::Background } else { App::Foreground });
        fixture
    }

    pub(crate) fn inspect(&self) -> Vec<DisplayInfo> {
        IDS.iter().enumerate().map(|(i, id)| DisplayInfo { key: (*id).into(),
            label: ["Fixture OLED A", "Fixture OLED B"][i].into(),
            state: if i == 1 && !self.second_hdr { Availability::HdrOff } else { Availability::Ready(self.prefs[i]) },
        }).collect()
    }
    pub(crate) fn picked_app(&self) -> String { APP.into() }
    pub(crate) fn running(&self) -> &BTreeSet<String> { &self.running }
    pub(crate) fn set_targets<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) {
        let next: BTreeSet<_> = ids.into_iter().filter(|id| IDS.contains(id)).map(str::to_owned).collect();
        for removed in self.targets.difference(&next) {
            self.detector.retire_display(removed);
            self.released.remove(removed);
        }
        self.targets = next;
    }
    pub(crate) fn content(&self, id: &str) -> Content {
        match self.detector.vote(id, self.now) {
            Some(Vote::Pending) if self.trace_ready => Content::Pending,
            Some(Vote::Matched) if self.trace_ready => Content::Playing,
            Some(_) => Content::Held,
            None if self.released.contains(id) => Content::Released,
            None => Content::Unknown,
        }
    }
    fn set_app(&mut self, app: App) {
        self.app = app;
        if app == App::Stopped {
            self.running.remove(APP);
            self.send(Signal::Exit);
        } else { self.running.insert(APP.into()); }
    }
    fn send(&mut self, s: Signal) {
        let before = IDS.map(|id| self.detector.vote(id, self.now).is_some());
        self.sample += 1;
        match s {
            Signal::Start if self.app != App::Stopped => {
                self.detector.positive_start(PLAYER, self.sample, self.targets.clone(), self.now)
            }
            Signal::HintA | Signal::HintB if self.app != App::Stopped => {
                self.detector.hint(PLAYER, self.sample, IDS[usize::from(s == Signal::HintB)], self.now)
            }
            Signal::End => self.detector.ambiguous_end(PLAYER, self.sample),
            Signal::Exit => self.detector.process_exited(PLAYER),
            Signal::Advance => {
                self.now += Duration::from_secs(11);
                self.sample += 110_000_000;
                self.detector.expire(self.now);
            }
            Signal::Lose => { self.detector.lose(); self.trace_ready = false; }
            Signal::Ready => { self.detector.ready(); self.trace_ready = true; }
            _ => {}
        }
        for (i, id) in IDS.iter().enumerate() {
            if self.detector.vote(id, self.now).is_some() { self.released.remove(*id); }
            else if before[i] { self.released.insert((*id).into()); }
        }
    }
    pub(crate) fn controls(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        ui.label("Simulation only: no real display or playback access");
        let mut app = self.app;
        let apps = [(App::Stopped,"Stopped"),(App::Foreground,"Foreground"),(App::Background,"Background")];
        egui::ComboBox::from_label("Fixture player").selected_text(apps.iter().find(|x| x.0 == app).unwrap().1)
            .show_ui(ui, |ui| { for (value, label) in apps { ui.selectable_value(&mut app, value, label); } });
        if app != self.app { self.set_app(app); changed = true; }
        let signals = [(Signal::Start,"Positive DV start"),(Signal::HintA,"Display hint: OLED A"),
            (Signal::HintB,"Display hint: OLED B"),(Signal::End,"Ambiguous stream end"),
            (Signal::Exit,"Player exited"),(Signal::Advance,"Advance 11 seconds"),
            (Signal::Lose,"Lose trace"),(Signal::Ready,"Trace ready")];
        egui::ComboBox::from_label("Fixture event").selected_text(signals.iter().find(|x| x.0 == self.signal).unwrap().1)
            .show_ui(ui, |ui| { for (value, label) in signals { ui.selectable_value(&mut self.signal, value, label); } });
        if ui.button("Send fixture event").clicked() {
            if self.signal == Signal::Exit { self.set_app(App::Stopped); } else { self.send(self.signal); }
            changed = true;
        }
        if ui.checkbox(&mut self.second_hdr, "HDR active on fixture OLED B").changed() {
            self.detector.retire_display(IDS[1]); changed = true;
        }
        if ui.button("Simulate external format change on OLED A").clicked() {
            self.prefs[0] = match self.prefs[0] { Preference::Hdr10 => Preference::DolbyVision, Preference::DolbyVision => Preference::Hdr10 };
            changed = true;
        }
        ui.small(if self.trace_ready { "Synthetic trace ready" } else { "Synthetic trace lost; no fresh playback evidence" });
        changed
    }
    #[cfg(any(test, feature = "developer-webhooks-transport"))]
    pub(crate) fn take_events(&mut self) -> Vec<crate::developer_event_wire::EventPayload> {
        std::mem::take(&mut self.events)
    }
}

impl Display for Fixture {
    fn observe(&mut self, id: &str) -> Option<Observation> {
        let i = IDS.iter().position(|v| *v == id)?;
        if i == 1 && !self.second_hdr { return None; }
        Some(Observation { preference: self.prefs[i], route: (7, 0, i as u32 + 1) })
    }
    fn change(&mut self, id: &str, before: &Observation, next: Preference, reason: Reason) -> bool {
        if self.observe(id).as_ref() != Some(before) || before.preference == next { return false; }
        let Some(i) = IDS.iter().position(|v| *v == id) else { return false };
        #[cfg(any(test, feature = "developer-webhooks-transport"))]
        let event = {
            use crate::developer_event_wire::{EventPayload, HdrFormat, HdrTrigger};
            let fmt = |p| match p { Preference::DolbyVision => HdrFormat::DolbyVision, Preference::Hdr10 => HdrFormat::Hdr10 };
            let trigger = match reason { Reason::Baseline => HdrTrigger::Restore, Reason::Manual => HdrTrigger::Manual,
                Reason::Application => HdrTrigger::AppRule, Reason::Playback => HdrTrigger::PlaybackMatch,
                Reason::PlaybackPending => HdrTrigger::PlaybackPending, _ => return false };
            move |verified| EventPayload::HdrPreference { verified, previous: fmt(before.preference), preference: fmt(next), trigger }
        };
        #[cfg(not(any(test, feature = "developer-webhooks-transport")))]
        let _ = reason;
        #[cfg(any(test, feature = "developer-webhooks-transport"))]
        {
            // Retain at most 16 complete event pairs if the synthetic reader is idle.
            if self.events.len() == 32 { self.events.drain(..2); }
            self.events.push(event(false));
        }
        self.prefs[i] = next;
        if self.observe(id).is_none_or(|obs| obs.preference != next || obs.route != before.route) { return false; }
        #[cfg(any(test, feature = "developer-webhooks-transport"))]
        self.events.push(event(true));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{developer_event_wire::EventPayload, hdr_preference::{Policy, Rule}};

    #[test]
    fn hdr_running_rule_survives_blur_then_restores_after_exit_and_follow() {
        let mut f = Fixture::default();
        let mut p = Policy::default();
        let id = IDS[0];
        let rules = [Rule { display: id.into(), executable: f.picked_app(), enabled: true, preference: Preference::DolbyVision }];
        let tick = |p: &mut Policy, f: &mut Fixture| {
            let running = f.running().clone();
            p.reconcile(id, true, &rules, Some(&running), false, Content::Unknown, f)
        };
        for focus in [App::Foreground, App::Background] {
            f.set_app(focus);
            assert_eq!(tick(&mut p, &mut f), Reason::Application);
            assert_eq!(f.prefs[0], Preference::DolbyVision);
        }
        assert_eq!(f.take_events().len(), 2);
        p.manual(Preference::Hdr10);
        assert_eq!(tick(&mut p, &mut f), Reason::Manual);
        assert_eq!(f.prefs[0], Preference::Hdr10);
        p.follow();
        assert_eq!(tick(&mut p, &mut f), Reason::Application);
        f.set_app(App::Stopped);
        assert_eq!(tick(&mut p, &mut f), Reason::Baseline);
        assert_eq!(f.prefs, [Preference::Hdr10; 2]);
    }

    #[test]
    fn hdr_positive_with_unknown_route_then_known_display_only() {
        let mut f = Fixture::default();
        let mut policies = [Policy::default(), Policy::default()];
        f.set_targets(IDS);
        f.set_app(App::Background);
        let tick = |policies: &mut [Policy; 2], f: &mut Fixture| {
            for (policy, id) in policies.iter_mut().zip(IDS) {
                policy.reconcile(id, true, &[], None, true, f.content(id), f);
            }
        };
        tick(&mut policies, &mut f);
        assert!(f.take_events().is_empty());
        f.send(Signal::Start);
        tick(&mut policies, &mut f);
        assert_eq!(f.prefs, [Preference::DolbyVision; 2]);
        f.send(Signal::HintB);
        tick(&mut policies, &mut f);
        assert_eq!(f.prefs, [Preference::Hdr10, Preference::DolbyVision]);
        f.set_app(App::Stopped);
        tick(&mut policies, &mut f);
        assert_eq!(f.prefs, [Preference::Hdr10; 2]);
    }

    #[test]
    fn selected_target_handles_positive_hint_loss_and_exit() {
        let mut f = Fixture::default();
        f.set_targets([IDS[0]]);
        f.set_app(App::Background);
        f.send(Signal::Start);
        assert_eq!(f.content(IDS[0]), Content::Pending);
        assert_eq!(f.content(IDS[1]), Content::Unknown);
        f.send(Signal::HintA);
        assert_eq!(f.content(IDS[0]), Content::Playing);
        f.send(Signal::End);
        assert_eq!(f.content(IDS[0]), Content::Held);
        f.send(Signal::Lose);
        assert_eq!(f.content(IDS[0]), Content::Held);
        f.set_app(App::Stopped);
        assert_eq!(f.content(IDS[0]), Content::Released);
    }

    #[test]
    fn background_rule_outranks_playback_and_manual_wins_without_native_io() {
        let mut f = Fixture::default();
        let mut p = Policy::default();
        let rule = Rule { display: IDS[0].into(), executable: f.picked_app(), enabled: true, preference: Preference::Hdr10 };
        f.set_targets([IDS[0]]);
        f.set_app(App::Background);
        f.send(Signal::Start);
        let running = f.running().clone();
        let content = f.content(IDS[0]);
        assert_eq!(p.reconcile(IDS[0], true, &[rule], Some(&running), true, content, &mut f), Reason::Application);
        assert!(f.take_events().is_empty());
        p.manual(Preference::DolbyVision);
        assert_eq!(p.reconcile(IDS[0], true, &[], Some(&running), true, content, &mut f), Reason::Manual);
        let events = f.take_events();
        assert!(matches!(events.as_slice(), [EventPayload::HdrPreference { verified: false, .. }, EventPayload::HdrPreference { verified: true, .. }]));
        assert_eq!(f.inspect()[0].state, Availability::Ready(Preference::DolbyVision));
        f.second_hdr = false;
        assert!(f.observe(IDS[1]).is_none());
    }
}
