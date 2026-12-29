//! Fake owner contract for scoped Setup operations, not installed in production.
//! A future adapter maps only to Wizard::validate, check cancellation/advance,
//! and the existing explicit selection save. It must not use Identify or Install.
use crate::firmware::Board;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Device {
    port_lease: u64,
    physical_interface: u64,
    board: Board,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Binding {
    generation: u64,
    focus: u64,
    settings_revision: [u8; 32],
    catalog_epoch: u64,
    listing: u64,
    slot: u8,
    device: Device,
}

impl Binding {
    fn valid(self) -> bool {
        self.generation != 0 && self.focus != 0 && self.catalog_epoch != 0 && self.listing != 0
            && self.slot < 16 && self.device.port_lease != 0 && self.device.physical_interface != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage { CheckReady, Checking, SelectionReady, Unavailable }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OwnerView { binding: Binding, stage: Stage }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice { Check, PersistSelected }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LocalReview {
    id: u64,
    until: Instant,
    purpose: Choice,
    view: OwnerView,
}

// Proof is issued only by owner-side Wizard completion with affirmative fresh
// health evidence *and* independently checked physical interface continuity.
// A port string or bridge model on its own is not physical identity.
#[derive(Clone, Copy)]
enum Result { Verified(Device), Failed }

trait OwnerAdapter {
    fn start_health_check(&mut self, job: u64, binding: Binding) -> bool;
    fn cancel_health_check(&mut self, job: u64);
    fn persist_explicit_selection(&mut self, binding: Binding) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Work {
    Idle,
    Running { id: u64, binding: Binding, until: Instant },
    Draining { id: u64 },
    Verified { binding: Binding, until: Instant },
}

struct Adapter {
    next: u64,
    review: Option<LocalReview>,
    work: Work,
}

impl Default for Adapter {
    fn default() -> Self { Self { next: 0, review: None, work: Work::Idle } }
}

impl Adapter {
    fn propose(
        &mut self, purpose: Choice, now: Instant, view: OwnerView, owner: &mut impl OwnerAdapter,
    ) -> Option<LocalReview> {
        self.reconcile(now, Some(view), owner);
        if self.review.is_some() || !view.binding.valid() || !self.can_propose(purpose, now, view) { return None; }
        self.next = self.next.checked_add(1)?;
        let review = LocalReview { id: self.next, until: now.checked_add(Duration::from_secs(15))?, purpose, view };
        self.review = Some(review);
        Some(review)
    }

    fn can_propose(&self, purpose: Choice, now: Instant, view: OwnerView) -> bool {
        match (purpose, view.stage, self.work) {
            (Choice::Check, Stage::CheckReady, Work::Idle) => true,
            (Choice::PersistSelected, Stage::SelectionReady, Work::Verified { binding, until }) =>
                binding == view.binding && now < until,
            _ => false,
        }
    }

    // Must be called from the trusted foreground approval UI, never from the
    // child request itself. Consuming this approval does not grant another action.
    fn approve_locally(
        &mut self, review: LocalReview, now: Instant, view: OwnerView, owner: &mut impl OwnerAdapter,
    ) -> bool {
        self.reconcile(now, Some(view), owner);
        if self.review != Some(review) || review.view != view || !self.can_propose(review.purpose, now, view) {
            return false;
        }
        self.review = None;
        match review.purpose {
            Choice::Check => {
                let Some(until) = now.checked_add(Duration::from_secs(30)) else { return false };
                if !owner.start_health_check(review.id, view.binding) { return false; }
                self.work = Work::Running { id: review.id, binding: view.binding, until };
                true
            }
            Choice::PersistSelected => {
                self.work = Work::Idle;
                owner.persist_explicit_selection(view.binding)
            }
        }
    }

    fn reconcile(&mut self, now: Instant, current: Option<OwnerView>, owner: &mut impl OwnerAdapter) {
        if self.review.is_some_and(|review| Some(review.view) != current || now >= review.until) {
            self.review = None;
        }
        match self.work {
            Work::Running { id, binding, until } if now >= until || !current.is_some_and(|view|
                view.binding == binding && view.stage != Stage::Unavailable) => {
                self.work = Work::Draining { id };
                owner.cancel_health_check(id);
            }
            Work::Verified { binding, until } if now >= until || !current.is_some_and(|view|
                view.binding == binding && view.stage == Stage::SelectionReady) => {
                self.work = Work::Idle;
            }
            _ => (),
        }
    }

    fn cancel_locally(&mut self, job: u64, now: Instant, current: OwnerView, owner: &mut impl OwnerAdapter) -> bool {
        self.reconcile(now, Some(current), owner);
        if let Work::Running { id, binding, .. } = self.work {
            if current.binding == binding && job == id {
                self.review = None;
                self.work = Work::Draining { id };
                owner.cancel_health_check(id);
                return true;
            }
        }
        false
    }

    // Terminal means the actual Wizard worker has released its owned route.
    // A stale/cancelled job's completion can drain it but can never grant proof.
    fn terminal(
        &mut self, id: u64, now: Instant, view: Option<OwnerView>, result: Result,
        owner: &mut impl OwnerAdapter,
    ) {
        self.reconcile(now, view, owner);
        match self.work {
            Work::Draining { id: pending } if pending == id => self.work = Work::Idle,
            Work::Running { id: pending, binding, .. } if pending == id => {
                self.work = Work::Idle;
                if view == Some(OwnerView { binding, stage: Stage::SelectionReady })
                    && matches!(result, Result::Verified(device) if device == binding.device)
                {
                    if let Some(until) = now.checked_add(Duration::from_secs(30)) {
                        self.work = Work::Verified { binding, until };
                    }
                }
            }
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Fake {
        started: Vec<(u64, Binding)>,
        canceled: Vec<u64>,
        persisted: Vec<Binding>,
    }
    impl OwnerAdapter for Fake {
        fn start_health_check(&mut self, job: u64, binding: Binding) -> bool {
            self.started.push((job, binding)); true
        }
        fn cancel_health_check(&mut self, job: u64) { self.canceled.push(job); }
        fn persist_explicit_selection(&mut self, binding: Binding) -> bool {
            self.persisted.push(binding); true
        }
    }
    fn ready() -> OwnerView {
        OwnerView { binding: Binding {
            generation: 1, focus: 2, settings_revision: [4; 32], catalog_epoch: 3, listing: 5, slot: 0,
            device: Device { port_lease: 9, physical_interface: 10, board: Board::S3 },
        }, stage: Stage::CheckReady }
    }
    #[test]
    fn check_and_selection_need_separate_one_use_local_approvals() {
        let now = Instant::now();
        let view = ready();
        let verified = OwnerView { stage: Stage::SelectionReady, ..view };
        let mut dummy = Fake::default();
        let mut adapter = Adapter::default();
        let review = adapter.propose(Choice::Check, now, view, &mut dummy).unwrap();
        assert!(dummy.started.is_empty());
        assert!(adapter.approve_locally(review, now, view, &mut dummy));
        assert!(!adapter.approve_locally(review, now, view, &mut dummy));
        adapter.terminal(review.id, now, Some(verified), Result::Verified(view.binding.device), &mut dummy);
        assert!(dummy.persisted.is_empty());
        let select = adapter.propose(Choice::PersistSelected, now, verified, &mut dummy).unwrap();
        assert!(adapter.approve_locally(select, now, verified, &mut dummy));
        assert!(!adapter.approve_locally(select, now, verified, &mut dummy));
        assert_eq!(dummy.persisted, [view.binding]);
        assert_eq!(dummy.started, [(review.id, view.binding)]);
    }
    #[test]
    fn wrong_identity_focus_revision_and_late_results_never_select() {
        let now = Instant::now();
        let view = ready();
        for mismatch in 0..8 {
            let mut dummy = Fake::default();
            let mut adapter = Adapter::default();
            let review = adapter.propose(Choice::Check, now, view, &mut dummy).unwrap();
            assert!(adapter.approve_locally(review, now, view, &mut dummy));
            let mut end = OwnerView { stage: Stage::SelectionReady, ..view };
            let mut device = view.binding.device;
            let mut when = now;
            match mismatch {
                0 => end.binding.focus += 1,
                1 => end.binding.settings_revision[0] ^= 1,
                2 => end.binding.listing += 1,
                3 => end.binding.catalog_epoch += 1,
                4 => device.physical_interface += 1,
                5 => device.board = Board::C3,
                6 => when += Duration::from_secs(31),
                _ => end.stage = Stage::Unavailable,
            }
            adapter.terminal(review.id, when, Some(end), Result::Verified(device), &mut dummy);
            assert!(adapter.propose(Choice::PersistSelected, when, end, &mut dummy).is_none());
            assert!(dummy.persisted.is_empty());
        }
    }
    #[test]
    fn cancellation_and_orphaning_drain_before_another_check_and_discard_late_proof() {
        let now = Instant::now();
        let view = ready();
        for explicit in [true, false] {
            let mut dummy = Fake::default();
            let mut adapter = Adapter::default();
            let review = adapter.propose(Choice::Check, now, view, &mut dummy).unwrap();
            assert!(adapter.approve_locally(review, now, view, &mut dummy));
            let checking = OwnerView { stage: Stage::Checking, ..view };
            if explicit {
                assert!(!adapter.cancel_locally(review.id + 30, now, checking, &mut dummy));
                assert!(adapter.cancel_locally(review.id, now, checking, &mut dummy));
            }
            else { adapter.reconcile(now, None, &mut dummy); }
            assert!(!adapter.cancel_locally(review.id, now, checking, &mut dummy));
            assert!(adapter.propose(Choice::Check, now, view, &mut dummy).is_none());
            adapter.terminal(review.id + 30, now, None, Result::Failed, &mut dummy);
            assert!(adapter.propose(Choice::Check, now, view, &mut dummy).is_none());
            let verified = OwnerView { stage: Stage::SelectionReady, ..view };
            adapter.terminal(review.id, now, Some(verified), Result::Verified(view.binding.device), &mut dummy);
            assert!(adapter.propose(Choice::PersistSelected, now, verified, &mut dummy).is_none());
            assert!(adapter.propose(Choice::Check, now, view, &mut dummy).is_some());
            assert_eq!(dummy.canceled, [review.id]);
        }
    }
    #[test]
    fn review_expires_or_is_revoked_before_any_job_launch() {
        let now = Instant::now();
        let view = ready();
        let mut dummy = Fake::default();
        let mut adapter = Adapter::default();
        let first = adapter.propose(Choice::Check, now, view, &mut dummy).unwrap();
        assert!(!adapter.approve_locally(first, now + Duration::from_secs(15), view, &mut dummy));
        let next = adapter.propose(Choice::Check, now, view, &mut dummy).unwrap();
        adapter.reconcile(now, None, &mut dummy);
        assert!(!adapter.approve_locally(next, now, view, &mut dummy));
        assert!(dummy.started.is_empty());
    }
}
