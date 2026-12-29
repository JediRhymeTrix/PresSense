//! Windows adapter for the independent HDR preference. The two preference
//! requests are undocumented; no other DisplayConfig setter is used.
use crate::hdr_preference::{Display, Observation, Preference, Reason};
use std::{mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Devices::Display::{
        DisplayConfigGetDeviceInfo, DisplayConfigSetDeviceInfo, GetDisplayConfigBufferSizes,
        QueryDisplayConfig, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
        DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
        DISPLAYCONFIG_TARGET_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
    },
    Foundation::{ERROR_INSUFFICIENT_BUFFER, LUID},
};

const GET_PREFERENCE: i32 = -44;
const SET_PREFERENCE: i32 = -43;
const GET_ADVANCED_COLOR_INFO_2: i32 = 15;
const HDR_USER_ENABLED: u32 = 1 << 5;
const COLOR_MODE_HDR: i32 = 2;
const MAX_DISPLAY_ROWS: u32 = 4096;

#[repr(C)]
struct PreferenceSet {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    preference: u32,
}

#[repr(C)]
struct PreferenceGet {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    preference: u32,
    reserved: u32,
}

#[repr(C)]
struct AdvancedColorInfo2 {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    flags: u32,
    color_encoding: i32,
    bits_per_color: u32,
    active_color_mode: i32,
}

const _: () = assert!(size_of::<DISPLAYCONFIG_DEVICE_INFO_HEADER>() == 20);
const _: () = assert!(size_of::<PreferenceSet>() == 24);
const _: () = assert!(size_of::<PreferenceGet>() == 28);
const _: () = {
    use std::mem::{align_of, offset_of};
    assert!(size_of::<AdvancedColorInfo2>() == 36);
    assert!(align_of::<PreferenceGet>() == 4 && align_of::<PreferenceSet>() == 4);
    assert!(offset_of!(DISPLAYCONFIG_DEVICE_INFO_HEADER, adapterId) == 8);
    assert!(offset_of!(DISPLAYCONFIG_DEVICE_INFO_HEADER, id) == 16);
    assert!(offset_of!(PreferenceGet, preference) == 20);
    assert!(offset_of!(PreferenceGet, reserved) == 24);
    assert!(offset_of!(PreferenceSet, preference) == 20);
};

#[derive(Clone, Copy)]
struct Target {
    adapter: LUID,
    id: u32,
}

impl Target {
    fn route(self) -> (u32, i32, u32) { (self.adapter.LowPart, self.adapter.HighPart, self.id) }

    fn header<T>(self, kind: i32) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
        DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: kind,
            size: size_of::<T>() as u32,
            adapterId: self.adapter,
            id: self.id,
        }
    }

    fn name(self) -> Option<(String, String)> {
        let mut packet = DISPLAYCONFIG_TARGET_DEVICE_NAME {
            header: self.header::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME),
            ..Default::default()
        };
        if unsafe { DisplayConfigGetDeviceInfo(&mut packet.header) } != 0 {
            return None;
        }
        Some((wide_z(&packet.monitorDevicePath)?, wide_z(&packet.monitorFriendlyDeviceName).unwrap_or_default()))
    }

    fn hdr_active(self) -> Option<bool> {
        let mut hdr = AdvancedColorInfo2 {
            header: self.header::<AdvancedColorInfo2>(GET_ADVANCED_COLOR_INFO_2),
            flags: 0,
            color_encoding: 0,
            bits_per_color: 0,
            active_color_mode: 0,
        };
        if unsafe { DisplayConfigGetDeviceInfo(&mut hdr.header) } != 0 { return None; }
        Some(hdr_active(hdr.flags, hdr.active_color_mode))
    }

    fn read(self) -> Option<Observation> {
        if self.hdr_active()? == false { return None; }
        self.read_preference()
    }

    fn read_preference(self) -> Option<Observation> {
        let mut pref = PreferenceGet {
            header: self.header::<PreferenceGet>(GET_PREFERENCE),
            preference: 0,
            reserved: 0,
        };
        if unsafe { DisplayConfigGetDeviceInfo(&mut pref.header) } != 0 {
            return None;
        }
        Some(Observation { preference: Preference::from_wire(pref.preference)?, route: self.route() })
    }
}

fn hdr_active(flags: u32, mode: i32) -> bool {
    flags & HDR_USER_ENABLED != 0 && mode == COLOR_MODE_HDR
}

fn wide_z(text: &[u16]) -> Option<String> {
    let end = text.iter().position(|v| *v == 0)?;
    (end != 0).then(|| String::from_utf16(&text[..end]).ok()).flatten()
}

fn active_paths() -> Option<Vec<DISPLAYCONFIG_PATH_INFO>> {
    // Query sizes again only on documented topology churn, with a bounded read-only retry.
    for _ in 0..3 {
        let (mut paths, mut modes) = (0, 0);
        if unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes) } != 0
            || paths == 0 || modes == 0 || paths > MAX_DISPLAY_ROWS || modes > 2 * MAX_DISPLAY_ROWS
        {
            return None;
        }
        let mut p = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut m = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        let result = unsafe {
            QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut paths, p.as_mut_ptr(), &mut modes, m.as_mut_ptr(), null_mut())
        };
        if result == ERROR_INSUFFICIENT_BUFFER { continue; }
        if result != 0 || paths as usize > p.len() || modes as usize > m.len() { return None; }
        p.truncate(paths as usize);
        return Some(p);
    }
    None
}

fn resolve(monitor: &str) -> Option<Target> {
    if !crate::hdr_process_windows::interactive_console() { return None; }
    let mut unique = None;
    for path in active_paths()? {
        if path.targetInfo.targetAvailable == 0 { return None; }
        let target = Target { adapter: path.targetInfo.adapterId, id: path.targetInfo.id };
        let (device_path, _) = target.name()?;
        if device_path.eq_ignore_ascii_case(monitor) {
            if unique.is_some() { return None; }
            unique = Some(target);
        }
    }
    unique
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Availability {
    Unavailable,
    Ready(Preference),
    HdrOff,
    Unsupported,
    Ambiguous,
}

#[derive(Clone)]
pub(crate) struct DisplayInfo {
    pub(crate) key: String,
    pub(crate) label: String,
    pub(crate) state: Availability,
}

/// One-shot display discovery; never arms monitoring or changes preferences.
pub(crate) fn inspect() -> Option<Vec<DisplayInfo>> {
    if !crate::hdr_process_windows::interactive_console() { return None; }
    let mut targets = Vec::new();
    for path in active_paths()? {
        if path.targetInfo.targetAvailable == 0 { return None; }
        let target = Target { adapter: path.targetInfo.adapterId, id: path.targetInfo.id };
        let (key, label) = target.name()?;
        targets.push((key.to_ascii_lowercase(), label, target));
    }
    Some(targets.iter().enumerate().filter_map(|(index, (key, label, target))| {
        if targets[..index].iter().any(|entry| entry.0 == *key) { return None; }
        let state = if targets[index+1..].iter().any(|entry| entry.0 == *key) {
            Availability::Ambiguous
        } else {
            match target.hdr_active() {
                Some(true) => target.read_preference().map_or(Availability::Unsupported, |o| Availability::Ready(o.preference)),
                Some(false) => Availability::HdrOff,
                None => Availability::Unsupported,
            }
        };
        Some(DisplayInfo { key: key.clone(), label: label.clone(), state })
    }).collect())
}

#[cfg(pressense_hdr_playback)]
pub(crate) fn known_exact_target(id: &str) -> bool { resolve(id).is_some() }

pub(crate) fn read_current(id: &str) -> Availability {
    let Some(target) = resolve(id) else { return Availability::Unavailable; };
    match target.hdr_active() {
        Some(true) => target.read_preference().map_or(Availability::Unsupported, |state| Availability::Ready(state.preference)),
        Some(false) => Availability::HdrOff,
        None => Availability::Unsupported,
    }
}

#[derive(Default)]
pub(crate) struct WindowsDisplay {
    pub(crate) quick_guard: Option<crate::alerts::PreviewGuard>,
    pub(crate) quick_withdrawn: bool,
    #[cfg(pressense_hdr_playback)]
    pub(crate) provisional_expiry: Option<std::time::Instant>,
    #[cfg(pressense_hdr_playback)]
    pub(crate) trace_guard: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    #[cfg(feature = "developer-webhooks-transport")]
    pub(crate) event_sink: Option<(
        crate::developer_live::LiveEvents, crate::developer_live::HdrScope,
    )>,
}

impl WindowsDisplay {
    #[cfg(feature = "developer-webhooks-transport")]
    fn report(&self, current: Preference, next: Preference, reason: Reason, verified: bool) {
        use crate::developer_event_wire::{EventPayload, HdrFormat, HdrTrigger};
        let Some((events, scope)) = &self.event_sink else { return; };
        let convert = |preference| match preference {
            Preference::Hdr10 => HdrFormat::Hdr10,
            Preference::DolbyVision => HdrFormat::DolbyVision,
        };
        let trigger = match reason {
            Reason::Baseline => HdrTrigger::Restore, Reason::Application => HdrTrigger::AppRule,
            Reason::Manual => HdrTrigger::Manual, Reason::Playback => HdrTrigger::PlaybackMatch,
            Reason::PlaybackPending => HdrTrigger::PlaybackPending,
            _ => return,
        };
        events.publish_hdr(scope, EventPayload::HdrPreference {
            verified, previous: convert(current), preference: convert(next), trigger,
        });
    }
}


impl Display for WindowsDisplay {
    fn observe(&mut self, monitor: &str) -> Option<Observation> {
        resolve(monitor)?.read()
    }

    fn withdrawn_before_write(&self) -> bool { self.quick_withdrawn }

    fn change(&mut self, monitor: &str, before: &Observation, desired: Preference, _reason: Reason) -> bool {
        self.quick_withdrawn = false;
        if desired == before.preference { return false; }
        let Some(first) = resolve(monitor) else { return false };
        if first.read().as_ref() != Some(before) { return false; }
        // The undocumented API has no atomic compare-and-swap. Recheck the route
        // immediately before the sole write, then require fresh readback.
        let Some(current) = resolve(monitor) else { return false };
        if current.route() != before.route || current.read().as_ref() != Some(before) {
            return false;
        }
        if !crate::hdr_process_windows::interactive_console() { return false; }
        let packet = PreferenceSet {
            header: current.header::<PreferenceSet>(SET_PREFERENCE),
            preference: desired as u32,
        };
        #[cfg(pressense_hdr_playback)]
        if matches!(_reason, Reason::PlaybackPending | Reason::Playback)
            && self.trace_guard.as_ref().is_none_or(|loss| loss.load(std::sync::atomic::Ordering::Acquire)) {
            return false;
        }
        #[cfg(pressense_hdr_playback)]
        if _reason == Reason::PlaybackPending && self.provisional_expiry.is_none_or(|deadline| std::time::Instant::now() >= deadline) {
            return false;
        }
        if self.quick_guard.as_ref().is_some_and(|current| !current()) {
            self.quick_withdrawn = true;
            return false;
        }
        #[cfg(feature = "developer-webhooks-transport")]
        self.report(before.preference, desired, _reason, false);
        if unsafe { DisplayConfigSetDeviceInfo(&packet.header) } != 0 { return false; }
        let verified = self.observe(monitor).is_some_and(|after| after.route == before.route && after.preference == desired);
        #[cfg(feature = "developer-webhooks-transport")]
        if verified { self.report(before.preference, desired, _reason, true); }
        verified
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::offset_of;

    #[test]
    fn preference_packets_have_expected_windows_abi() {
        assert_eq!(offset_of!(DISPLAYCONFIG_DEVICE_INFO_HEADER, adapterId), 8);
        assert_eq!(offset_of!(DISPLAYCONFIG_DEVICE_INFO_HEADER, id), 16);
        assert_eq!(offset_of!(PreferenceGet, preference), 20);
        assert_eq!(offset_of!(PreferenceGet, reserved), 24);
        assert_eq!(offset_of!(PreferenceSet, preference), 20);
    }

    #[test]
    fn only_active_user_enabled_hdr_can_be_changed() {
        assert!(hdr_active(HDR_USER_ENABLED, COLOR_MODE_HDR));
        assert!(!hdr_active(HDR_USER_ENABLED, 0));
        assert!(!hdr_active(1 << 4, COLOR_MODE_HDR));
        assert!(!hdr_active(0, COLOR_MODE_HDR));
    }

    #[test]
    fn malformed_or_unterminated_monitor_identity_is_not_used() {
        assert!(wide_z(&[0, 0]).is_none());
        assert!(wide_z(&[0xD800, 0]).is_none());
        assert!(wide_z(&['x' as u16]).is_none());
        assert_eq!(wide_z(&['x' as u16, 0]).as_deref(), Some("x"));
    }
}
