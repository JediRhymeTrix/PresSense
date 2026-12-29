//! Compile/link qualification only; the native shim refuses every operation.
#![allow(dead_code)]

unsafe extern "C" {
    fn ps_sparkle_enabled() -> i32;
    fn ps_sparkle_manual_check(channel: u32) -> i32;
}

pub(crate) fn enabled() -> bool {
    // No arguments or process-external state cross this boundary.
    unsafe { ps_sparkle_enabled() == 1 }
}

pub(crate) fn manual_check(channel: crate::app_update_policy::Channel) -> bool {
    if !enabled() {
        return false;
    }
    let channel = match channel {
        crate::app_update_policy::Channel::Stable => 0,
        crate::app_update_policy::Channel::Beta => 1,
        crate::app_update_policy::Channel::Alpha => 2,
    };
    // A future enabled call must occur on the main thread and retain the
    // exact authorized profile and release transaction until completion.
    unsafe { ps_sparkle_manual_check(channel) == 1 }
}
