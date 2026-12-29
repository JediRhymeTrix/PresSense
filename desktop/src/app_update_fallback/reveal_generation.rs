//! Serializes revocation against the last nonexecuting Finder spawn.
use std::sync::{atomic::{AtomicBool, Ordering}, Mutex};

pub(crate) struct RevealGeneration(Mutex<bool>);

impl RevealGeneration {
    pub(crate) fn new() -> Self { Self(Mutex::new(true)) }

    pub(crate) fn revoke(&self) {
        if let Ok(mut live) = self.0.lock() { *live = false; }
    }

    pub(crate) fn dispatch_checked<P,T>(&self, owner: &AtomicBool, view: &dyn Fn()->bool,
        mut inspect: impl FnMut(&dyn Fn()->bool)->Option<P>, action: impl FnOnce(P)->T
    ) -> Option<T> {
        // Potentially slow Foundation checks, view callbacks and descriptor
        // cleanup are all outside the commit gate.
        let live = || owner.load(Ordering::Acquire) && view()
            && self.0.lock().is_ok_and(|admitted| *admitted);
        if !live() { return None; }
        let proof = inspect(&live)?;
        if !live() { return None; }
        let admitted = self.0.lock().ok()?;
        if !*admitted || !owner.load(Ordering::Acquire) { return None; }
        let result = action(proof);
        drop(admitted);
        // The real inspector captures an Arc owning every directory/item
        // descriptor; don't drop that custody until after the OS spawn.
        drop(inspect);
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn revoke_during_inspection_and_owner_retire_deny_dispatch() {
        for retire_owner in [false,true] {
            let generation = RevealGeneration::new();
            let owner = AtomicBool::new(true);
            let called = Cell::new(false);
            let result = generation.dispatch_checked(&owner,&|| true,|current|{
                assert!(current());
                if retire_owner { owner.store(false,Ordering::Release); }
                else { generation.revoke(); }
                assert!(!current());
                Some("old proof")
            },|_| called.set(true));
            assert!(result.is_none());
            assert!(!called.get());
        }
    }

    #[test]
    fn custody_survives_dispatch_and_absent_readback_has_no_action() {
        struct Custody<'a>(&'a Cell<bool>);
        impl Drop for Custody<'_> {fn drop(&mut self){self.0.set(true);}}
        let generation = RevealGeneration::new();
        let owner = AtomicBool::new(true);
        let dropped = Cell::new(false);
        let hold = Custody(&dropped);
        let found = generation.dispatch_checked(&owner,&|| true,move|_| {
            std::hint::black_box(&hold);
            Some(7)
        },|proof| {
            assert!(!dropped.get());
            proof
        });
        assert_eq!(found,Some(7));
        assert!(dropped.get());
        let absent = generation.dispatch_checked::<(),()>(&owner,&||true,|_|None,
            |_| panic!("missing quarantine readback must not dispatch"));
        assert!(absent.is_none());
    }
}
