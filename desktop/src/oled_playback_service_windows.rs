use super::{ArmResult, Lane, Slot, Status};
use std::{ffi::c_void, sync::{Arc, atomic::{AtomicBool, Ordering}}, time::Instant};

unsafe extern "C" {
    fn ps_oled_media_cancel_create() -> usize;
    fn ps_oled_media_cancel_signal(handle: usize);
    fn ps_oled_media_cancel_close(handle: usize);
    fn ps_oled_media_service(cancel: usize, context: *const c_void,
        emit: unsafe extern "C" fn(*const c_void, u32, u64) -> u64,
        release: unsafe extern "C" fn(*const c_void));
}

// The owned kernel event is shareable across owner and service threads;
// closing waits on Arc ownership, never the service worker itself.
static PROVIDER_BUSY: AtomicBool = AtomicBool::new(false);
struct Admission;
impl Admission {
    fn acquire() -> Option<Self> {
        PROVIDER_BUSY.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok().map(|_| Self)
    }
}
impl Drop for Admission {
    fn drop(&mut self) { PROVIDER_BUSY.store(false, Ordering::Release); }
}

struct Cancel(usize);
impl Drop for Cancel {
    fn drop(&mut self) { unsafe { ps_oled_media_cancel_close(self.0); } }
}
impl Cancel {
    fn signal(&self) { unsafe { ps_oled_media_cancel_signal(self.0); } }
    fn run(&self, lane: Arc<Lane>) {
        let raw = Arc::into_raw(lane).cast::<c_void>();
        unsafe { ps_oled_media_service(self.0, raw, emit, release); }
    }
}

unsafe extern "C" fn emit(context: *const c_void, op: u32, version: u64) -> u64 {
    // C++ Sink owns an Arc for the full duration of this callback, including
    // late invocations that temporarily acquire the weak Signal.
    let Some(lane) = (unsafe { context.cast::<Lane>().as_ref() }) else { return 0; };
    match op {
        1 => lane.invalidate(),
        2 if !lane.canceled() => lane.version(),
        3 => u64::from(lane.publish(version, Status::NotPlaying, Instant::now())),
        4 => u64::from(lane.publish(version, Status::Playing, Instant::now())),
        5 => { lane.revoke(); 1 }
        _ => 0,
    }
}
unsafe extern "C" fn release(context: *const c_void) {
    if !context.is_null() { drop(unsafe { Arc::from_raw(context.cast::<Lane>()) }); }
}

impl Slot {
    /// Only call at an effective armed-scope edge, never per idle step.
    /// The caller must latch attempted scope even if the provider is absent,
    /// and may retry only on a fresh arm after the last slot is reaped.
    pub(crate) fn arm_native(&mut self, scope: u64, now: Instant) -> ArmResult {
        self.reap();
        if scope == 0 { return ArmResult::Unavailable; }
        if self.job.is_some() { return ArmResult::PendingRetirement; }
        let Some(admission) = Admission::acquire() else { return ArmResult::PendingRetirement; };
        let handle = unsafe { ps_oled_media_cancel_create() };
        if handle == 0 { return ArmResult::Unavailable; }
        let worker = Arc::new(Cancel(handle));
        let owner = Arc::clone(&worker);
        if self.arm(scope, now, move || owner.signal(), move |lane| { let _hold = admission; worker.run(lane); }) {
            ArmResult::Started
        } else { ArmResult::Unavailable }
    }
}

#[cfg(test)]
#[test]
fn zero_scope_never_allocates_or_activates_native_service() {
    let mut slot = Slot::default();
    assert_eq!(slot.arm_native(0, Instant::now()), ArmResult::Unavailable);
    assert!(slot.job.is_none());
}
