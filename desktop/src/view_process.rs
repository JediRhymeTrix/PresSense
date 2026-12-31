//! Opt-in transient renderer; native actions stay in the resident owner. The child never constructs Desktop,
//! opens a profile, starts a helper, or serves CLI/MCP.
use crate::app::no_tray_close as close_wire;
use serde::{Deserialize, Serialize};
use crate::view_theme as theme_wire;
use crate::view_settings as settings_wire;
use std::{
    cell::Cell,
    fs::File,
    io::{self, Read, Write},
    os::windows::{ffi::OsStrExt, io::{FromRawHandle, OwnedHandle, AsRawHandle}},
    sync::{Arc, Condvar, Mutex, atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering}},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, HWND, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{GetProcessId, TerminateProcess, WaitForSingleObject},
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        WindowsAndMessaging::{GetAncestor, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindowVisible, PostThreadMessageW, ShowWindowAsync, SW_RESTORE, SW_SHOW, EVENT_SYSTEM_FOREGROUND, GA_ROOT, WINEVENT_OUTOFCONTEXT},
    },
};

const MAGIC: [u8; 8] = *b"PSVIEW01";
// The complete focused Settings snapshot can include bounded device labels,
// scoped revisions/replies, OLED rules and in-app toasts together. Native named
// I/O still chunks at 4 KiB and no snapshot is emitted while unfocused.
// Owner-to-renderer status only. Combined bounded panel summaries can exceed
// 12 KiB in JSON. Native pipe chunks and the separate 1 KiB command bound
// are unchanged; oversized status frames still fail before allocation.
const MAX: usize = 24 * 1024;
const STARTUP_BUDGET: std::time::Duration = std::time::Duration::from_secs(5);

unsafe extern "C" {
    fn ps_has_view_streams() -> i32;
    fn ps_view_ticks() -> u64;
    fn ps_view_same_session(pid: u32) -> i32;
    fn ps_local_session() -> bool;
    fn ps_start_readonly_view(exe: *const u16, process: *mut HANDLE, send: *mut HANDLE, recv: *mut HANDLE, lifetime_job: *mut HANDLE, headless: i32) -> u32;
}

pub(crate) fn ticks() -> u64 { unsafe { ps_view_ticks() } }

pub(crate) fn monotonic_micros(point: std::time::Instant) -> Option<u64> {
    static ANCHOR: std::sync::OnceLock<(std::time::Instant, u64)> = std::sync::OnceLock::new();
    let (reference, tick) = ANCHOR.get_or_init(|| (std::time::Instant::now(), ticks()));
    if *tick == 0 { return None; }
    if let Some(delta) = point.checked_duration_since(*reference) {
        tick.checked_add(u64::try_from(delta.as_micros()).ok()?)
    } else {
        tick.checked_sub(u64::try_from(reference.duration_since(point).as_micros()).ok()?)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Snapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updates: Option<crate::app_update_view::InformationView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(rename = "range_blip")]
    pub range_depth: Option<crate::app::range_blip::Projection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quick_hints: Option<crate::app::quick_access::Hints>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overview_debug: Option<crate::app::settings_view::DebugOverview>,
    #[cfg(feature = "developer-webhooks-transport")]
    pub developer_events: Option<crate::developer_view_wire::Projection>,
    pub title: String,
    pub reason: String,
    pub next: String,
    pub theme: Option<crate::view_theme::Committed>,
    pub reply: Option<crate::view_theme::Reply>,
    pub theme_writable: bool,
    pub absence: Option<settings_wire::Projection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notifications: Option<crate::app::settings_view::NotificationView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toast: Option<crate::alerts::ScopedToasts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware: Option<crate::app::settings_view::HardwareOverview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor_inputs: Option<crate::view_input::Projection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_reply: Option<crate::view_input::Reply>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<crate::wizard::view_setup::Projection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_reply: Option<crate::wizard::view_setup::Reply>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub setup_draft_ready: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<crate::app::settings_view::DisplaySummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_read: Option<crate::app::settings_view::DisplayReadReply>,
    #[serde(default)]
    pub display_check_available: bool,
    pub display_groups: Option<settings_wire::Projection>,
    pub display_group_configured: bool,
    pub display_group_clear_allowed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saver_offer: Option<u64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<(u8, bool)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect_draft: Option<crate::app::effects_view::Draft>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tune: Option<crate::app::tune_readout_view::ScopeSummary>,
    pub tune_connection: Option<crate::view_tune_connection::Projection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tune_draft: Option<crate::tuning::view_tune::Projection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tune_draft_revision: Option<[u8; 32]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tune_reply: Option<crate::tuning::view_tune::Reply>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_listing: Option<crate::view_camera::Projection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_status: Option<crate::view_camera::DiscoveryStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_test_reply: Option<crate::view_camera::TestReply>,
    #[serde(default)]
    pub camera_selection_ready: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shade: Option<crate::app::settings_view::ShadePreview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcuts: Option<crate::app::shortcut_settings_view::ViewState>,
    #[serde(default)]
    pub shortcuts_editable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oled_scope: Option<settings_wire::Projection>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub oled_can_enable_protection: bool,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oled_rules: Option<crate::view_oled_rules::Projection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oled_apps: Option<crate::view_oled_rules::CatalogView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oled_app_status: Option<crate::view_oled_rules::CatalogStatus>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub oled_capture_pending: bool,


    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<crate::app::background_settings_view::BackgroundState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup: Option<crate::app::startup_registration::Projection>,
    #[serde(default)]
    pub tray_close_editable: bool,
    pub settings: Option<crate::app::settings_view::General>,
}

pub(crate) fn bounded_label(text: &str, max_bytes: usize) -> String {
    let mut end = max_bytes.min(text.len());
    while !text.is_char_boundary(end) { end -= 1; }
    text[..end].chars().filter(|ch| !ch.is_control()).collect()
}

fn append_snapshot(out: &mut Vec<u8>, snapshot: &Snapshot) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(snapshot)?;
    if bytes.len() > MAX && snapshot.updates.is_some() {
        // Advisory metadata must never make an otherwise valid owner frame
        // fail; use the previous bounded panel omission in exceptional frames.
        let mut reduced = snapshot.clone();
        reduced.updates = None;
        bytes = serde_json::to_vec(&reduced)?;
    }
    if bytes.len() > MAX { return Err(io::ErrorKind::InvalidData.into()); }
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&bytes);
    Ok(())
}

fn write_snapshot(out: &mut impl Write, snapshot: &Snapshot) -> io::Result<()> {
    let mut frame = Vec::new();
    append_snapshot(&mut frame, snapshot)?;
    out.write_all(&frame)
}

fn read_snapshot(input: &mut impl Read) -> io::Result<Snapshot> {
    let mut magic = [0; 8];
    let mut len = [0; 4];
    input.read_exact(&mut magic)?;
    input.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if magic != MAGIC || len == 0 || len > MAX {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; len];
    input.read_exact(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}

fn write_projection(out: &mut impl Write, generation: u64, epoch: u64, snapshot: &Snapshot) -> io::Result<()> {
    let mut frame = Vec::new();
    frame.extend_from_slice(&generation.to_le_bytes());
    frame.extend_from_slice(&epoch.to_le_bytes());
    append_snapshot(&mut frame, snapshot)?;
    out.write_all(&frame)
}

enum OwnerFrame {
    Status(u64, Snapshot),
    Close(close_wire::Token, close_wire::Response),
    Effect(crate::effect_preview::Report),
}

fn read_owner_frame(input: &mut impl Read, generation: u64) -> io::Result<OwnerFrame> {
    let mut actual = [0; 8];
    let mut epoch = [0; 8];
    input.read_exact(&mut actual)?;
    input.read_exact(&mut epoch)?;
    let epoch = u64::from_le_bytes(epoch);
    if u64::from_le_bytes(actual) != generation || generation == 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if epoch == 0 {
        let (token, reply) = close_wire::read_reply(input, generation)?;
        Ok(OwnerFrame::Close(token, reply))
    } else if epoch == crate::effect_preview::CONTROL_EPOCH {
        Ok(OwnerFrame::Effect(crate::effect_preview::Report::read(input)?))
    } else { Ok(OwnerFrame::Status(epoch, read_snapshot(input)?)) }
}

fn read_projection(input: &mut impl Read, generation: u64) -> io::Result<(u64, Snapshot)> {
    match read_owner_frame(input, generation)? {
        OwnerFrame::Status(epoch, snapshot) => Ok((epoch, snapshot)),
        OwnerFrame::Close(_, _) | OwnerFrame::Effect(_) => Err(io::ErrorKind::InvalidData.into()),
    }
}

fn write_presented(out: &mut impl Write, epoch: u64, elapsed: u64) -> io::Result<()> {
    let mut bytes = [0; 17];
    bytes[0] = b'L';
    bytes[1..9].copy_from_slice(&epoch.to_le_bytes());
    bytes[9..17].copy_from_slice(&elapsed.to_le_bytes());
    out.write_all(&bytes)
}

fn read_presented(input: &mut impl Read) -> io::Result<(u64, u64)> {
    let mut data = [0; 16];
    input.read_exact(&mut data)?;
    let epoch = u64::from_le_bytes(data[..8].try_into().expect("fixed timing record"));
    let elapsed = u64::from_le_bytes(data[8..].try_into().expect("fixed timing record"));
    if epoch == 0 || elapsed > 10_000_000 { return Err(io::ErrorKind::InvalidData.into()); }
    Ok((epoch, elapsed))
}

#[cfg(test)]
#[test]
fn projected_labels_are_bounded_without_corrupting_utf8() {
    assert_eq!(bounded_label("OLED \u{1F4A1} on", 7), "OLED ");
    assert_eq!(bounded_label("Screen\nready", 128), "Screenready");
    let mut status = waiting();
    status.title = bounded_label(&"\\".repeat(300), 64);
    status.reason = bounded_label(&"\\".repeat(600), 224);
    status.next = bounded_label(&"Ã©".repeat(200), 128);
    status.toast = serde_json::from_value(serde_json::json!({
        "expires": 1000000, "color": vec![[0,0,0,255]; 3],
        "messages": vec!["ðŸ˜€".repeat(96); 4],
    })).unwrap();
    status.hardware = Some(crate::app::settings_view::HardwareOverview {
        input_targets: 6, input_shortcuts: 12, oled_enabled: true, oled_playback_only: false, oled_playback_unavailable: false, oled_activity: crate::app::settings_view::ProtectionActivity::Covering,
        oled_restoring: false, oled_pending: 0, oled_restore_error: false, oled_screens: 16, oled_rules: 32,
    });
    status.shortcuts = Some(crate::app::shortcut_settings_view::ViewState::from_saved(
        &crate::shortcuts::FEATURES.into_iter().map(|(key, _)| (key.into(), "Ctrl+Alt+Shift+F12".into())).collect(), 0
    ));
    status.shortcuts_editable = true;
    status.range_depth = crate::app::range_blip::Projection::from_report(
        crate::app::range_blip::Depth::try_from(64).unwrap(), 5_000, std::time::Duration::from_secs(10));
    let fullest_hint = || Some("\\".repeat(32));
    status.quick_hints = Some(crate::app::quick_access::Hints {
        summary: crate::app::quick_access::Summary { monitoring: crate::app::quick_access::MonitorState::Running, camera_on: true },
        monitor: fullest_hint(), camera: fullest_hint(), media: fullest_hint(), oled: fullest_hint(), hdr: None, hdr_chord: None,
        inputs: std::array::from_fn(|_| fullest_hint()),
        lifecycle: Some(crate::app::quick_access::Lifecycle { revision: [255; 32],
            monitoring: Some(crate::app::quick_access::MonitorState::Paused), quit: true, hdr: None }),
        reply: Some(crate::app::quick_access::LifecycleReply { request: u64::MAX, epoch: u64::MAX, admitted: true }),
    });
    status.display = Some(crate::app::settings_view::DisplaySummary {
        configured_outputs_checked: true, known_outputs: u8::MAX,
        saver_supported: true, saver_checked: Some(true),
    });
    status.oled_scope = Some(settings_wire::Projection {
        revision: [u8::MAX; 32], writable: false,
        reply: Some(settings_wire::Reply { request: 7, epoch: 2, preview: None, shortcut_issue: None,
            persisted: Some(settings_wire::Persisted { revision: [u8::MAX; 32],
                monitor: settings_wire::MonitorUpdate::OledRestorePending }) }),
    });
    let projection = status.oled_scope.unwrap();
    status.absence = Some(projection);
    status.notifications = Some(crate::app::settings_view::NotificationView {
        scope: projection, preview_ready: true, preview_running: true,
        preview_reply: projection.reply,
        context: crate::alerts::RuleContext { os_idle: false, camera: true, lock: true },
        rules: Default::default(),
    });
    status.settings = serde_json::from_value(serde_json::json!({
        "timing":{"absence":9999,"stale":9999,"return_ms":9999,"hysteresis":9999,
            "motion": vec![100;9], "still": vec![100;9], "learned":true},
        "media":{"available":true,"enabled":true,"toggle":true,"system_idle":true},
        "display_policy":"system_screensaver",
        "notification_matches_theme":true,
        "camera":{"os_idle":true,"selected":true,"enabled":true,"away":true,"returning":true,"away_sensitivity":100,"return_sensitivity":100},
        "power":{"keep_display":true,"keep_system":true,"lock_grace":99999}
    })).ok();
    assert!(status.settings.is_some());
    status.camera_listing = crate::view_camera::Listing::from_owner(1, 2, 3, [255; 32],
        (1..=8).map(|index| (format!("{index:064x}"), char::from(34).to_string().repeat(76))).collect(), "")
            .and_then(|list| list.project((1,2)));
    status.camera_status = Some(crate::view_camera::DiscoveryStatus { request: 3, epoch: 2, success: true });
    status.tune = Some(crate::app::tune_readout_view::ScopeSummary {
        learned_fields_present: true, verification_running: false, recorded_holdout: Some(true),
    });
    use crate::tuning::view_tune as tune_wire;
    let values = tune_wire::Values { absence_ms: 3_600_000, stale_ms: 10_000, return_ms: 2_000,
        hold_sensitivity: 30, motion: [100; 9], still: [100; 9], reduced_motion: true };
    status.tune_draft = Some(tune_wire::Projection { draft_id: u64::MAX, edit_revision: u64::MAX,
        saved: values, local: values, legacy_draft_pending: true,
        read_only_evidence: tune_wire::Evidence::RecordedIndependentHoldout });
    status.tune_draft_revision = Some([u8::MAX; 32]);
    status.tune_connection = Some(crate::view_tune_connection::Projection {
        holdout: None,
        holdout_wake_route_ready: false,
        apply_notice: None,
        removal: Some(crate::view_tune_connection::Removal::Confirm(u64::MAX)),
        phase: crate::view_tune_connection::Phase::WaitingForRadar,
        page: Some((u64::MAX, u64::MAX)),
        captures: Some(crate::view_tune_connection::Captures { complete: [true; 4], busy: false, comparison: true, accepting: true }),
        revision: [u8::MAX; 32],
        reply: Some(crate::view_tune_connection::Reply { request: u64::MAX, focus: u64::MAX, accepted: false }),
    });
    status.tune_reply = Some(tune_wire::Reply { request: u64::MAX, epoch: u64::MAX, accepted: true });
    status.startup = Some(crate::app::startup_registration::Projection {
        revision: [255; 32], status: crate::app::startup_registration::Status::DifferentEntry,
        offer: Some((u64::MAX, true)), reply: Some((u64::MAX, u64::MAX,
            crate::app::startup_registration::Outcome::Unconfirmed)), writable: true,
    });
    status.background = Some(crate::app::background_settings_view::BackgroundState {
        supported: true, portable: false, demo: false, tray: true, start_monitoring: true, registered: true,
    });
    status.theme = Some(crate::view_theme::Committed { theme: crate::view_theme::Theme::Oled, revision: u64::MAX });
    status.monitor_inputs = Some(crate::view_input::Projection {
        recovery: Some(crate::view_input::Outcome::InputSavedKeysUnavailable),
        epoch: u64::MAX, catalog: Some(crate::view_input::CatalogView { id: u64::MAX, slot: 5, inputs: vec![255; 32], assignable: true, new_target: Some("Display 65535".into()) }),
        rows: (0..6).map(|slot| crate::view_input::Row {
            label: char::from(34).to_string().repeat(48), slot, can_cycle: true, can_remove: true,
        }).collect(),
        ready: true, read_ready: true, add_ready: true,
        monitors: Some(crate::view_input::MonitorOffers {
            listing: u64::MAX, labels: vec!["Display 65535 (4294967295 x 4294967295)".into(); 8],
        }),
    });
    status.input_reply = Some(crate::view_input::Reply {
        request: u64::MAX, epoch: u64::MAX, outcome: crate::view_input::Outcome::SpawnedUnknown,
    });
    status.oled_rules = Some(crate::view_oled_rules::Projection {
        needs_brightness: true,
        override_panel: Some(crate::view_oled_rules::OverridePanel::max_wire_fixture()),
        override_check: None,
        labeled_listing: u64::MAX,
        screens: (0..8).map(|row| crate::view_oled_rules::ScreenRow {
            edit: crate::view_oled_rules::ScreenEdit { row, enabled: true, seconds: 86400,
                sources: crate::oled::Sources { pointer: true, focus: true, input: true }, method: crate::oled::Method::Dim(99) },
            location: crate::view_oled_rules::ScreenLocation::AtLastCheck(
                "Display 65535 (4294967295 x 4294967295)".into()),
        }).collect(),
        more_screens: true,
        screen_choices: Some(crate::view_oled_rules::ScreenChoices {
            listing: u64::MAX, labels: vec!["Display 65535 (4294967295 x 4294967295)".into(); 8],
        }),
        screen_check: Some(crate::view_oled_rules::CatalogStatus {
            request: u64::MAX, epoch: u64::MAX, success: true, capture: false,
        }),
        rows: vec![crate::view_oled_rules::Row { label: "b".repeat(60), foreground: true,
            action: crate::oled::Action::Inherit, playback: crate::oled::PlaybackPolicy::Require }; 8],
        more: true, may_choose_enable: true,
    });
    status.oled_apps = Some(crate::view_oled_rules::CatalogView { listing: u64::MAX, labels: vec!["c".repeat(60); 8], more: true });
    status.oled_app_status = Some(crate::view_oled_rules::CatalogStatus { request: u64::MAX, epoch: u64::MAX, success: true, capture: true });
    status.saver_offer = Some(u64::MAX);
    status.camera_test_reply = Some(crate::view_camera::TestReply {
        request: u64::MAX, epoch: u64::MAX, listing: u64::MAX, revision: [u8::MAX; 32],
        result: crate::view_camera::TestOutcome::PermissionDenied,
    });
    let mut frame = Vec::new();
    append_snapshot(&mut frame, &status).unwrap_or_else(|error| panic!("{error}: {} bytes", serde_json::to_vec(&status).unwrap().len()));
    assert_eq!(read_snapshot(&mut std::io::Cursor::new(frame)).unwrap(), status);
    let mut oversize = MAGIC.to_vec();
    oversize.extend_from_slice(&((MAX + 1) as u32).to_le_bytes());
    assert_eq!(read_snapshot(&mut oversize.as_slice()).unwrap_err().kind(), io::ErrorKind::InvalidData);
}

fn accept_focus(last: &AtomicU64, edge: ViewEdge) -> bool {
    let Some(packed) = edge.epoch.checked_mul(2).map(|epoch| epoch | u64::from(edge.focused)) else {
        return false;
    };
    last.fetch_update(Ordering::AcqRel, Ordering::Acquire, |value| {
        (edge.epoch > value >> 1).then_some(packed)
    }).is_ok()
}

fn current_projection(focused: bool, expected: u64, packet: (u64, Snapshot)) -> Option<Snapshot> {
    (focused && packet.0 == expected).then_some(packet.1)
}

fn accept_sidebar_projection(
    focused: bool, expected: u64, tick: u64, packet: (u64, Snapshot),
    cache: &mut crate::app::quick_access::SidebarCache,
) -> Option<Snapshot> {
    let epoch = packet.0;
    let mut snapshot = current_projection(focused, expected, packet)?;
    snapshot.range_depth = snapshot.range_depth.filter(|range| range.valid(tick));
    cache.observe(focused, expected, epoch, snapshot.quick_hints.as_ref().map(|hints| hints.summary));
    Some(snapshot)
}

#[test]
fn quick_sidebar_uses_current_split_projection_only_and_keeps_blur_status() {
    use crate::app::quick_access::{Hints, MonitorState, SidebarCache, Summary};
    let packet = |epoch, monitor, camera_on| {
        let mut snapshot = waiting();
        snapshot.title = "Live detail, never carried into the sidebar".into();
        snapshot.quick_hints = Some(Hints {
            summary: Summary { monitoring: monitor, camera_on },
            monitor: None, lifecycle: None, reply: None, camera: None, media: None,
            oled: None, hdr: None, hdr_chord: None, inputs: std::array::from_fn(|_| None),
        });
        (epoch, snapshot)
    };
    let mut cache = SidebarCache::default();
    assert!(accept_sidebar_projection(true, 1, 1_000, packet(1, MonitorState::Running, true), &mut cache).is_some());
    assert!(accept_sidebar_projection(false, 2, 1_000, packet(2, MonitorState::Paused, false), &mut cache).is_none());
    assert_eq!(cache.display(false, 2), (Some(Summary { monitoring: MonitorState::Running, camera_on: true }), false));
    assert!(accept_sidebar_projection(true, 3, 1_000, packet(1, MonitorState::Running, true), &mut cache).is_none());
    assert!(!cache.display(true, 3).1);
    assert!(accept_sidebar_projection(true, 3, 1_000, packet(3, MonitorState::Stopped, false), &mut cache).is_some());
    assert_eq!(cache.display(true, 3), (Some(Summary { monitoring: MonitorState::Stopped, camera_on: false }), true));
}

#[test]
fn radial_range_split_matching_epoch_still_discards_late_projection_and_never_caches_it() {
    use crate::app::range_blip::{Depth, Projection};
    let build = || {
        let mut snapshot = waiting();
        snapshot.range_depth = Projection::from_report(Depth::try_from(25).unwrap(), 3_000,
            std::time::Duration::from_millis(500));
        snapshot
    };
    let mut cache = Default::default();
    let delayed = accept_sidebar_projection(true, 1, 3_500, (1, build()), &mut cache).unwrap();
    assert!(delayed.range_depth.is_none());
    let fresh = accept_sidebar_projection(true, 1, 3_499, (1, build()), &mut cache).unwrap();
    assert!(fresh.range_depth.is_some());
    assert!(accept_sidebar_projection(false, 2, 3_499, (2, build()), &mut cache).is_none());
    assert!(accept_sidebar_projection(true, 3, 3_499, (2, build()), &mut cache).is_none());
    assert!(cache.display(true, 3).0.is_none());
}

fn waiting() -> Snapshot {
    Snapshot {
        title: "Waiting for owner status".into(),
        reason: String::new(),
        next: String::new(), theme: None, reply: None, theme_writable: false, range_depth: None, quick_hints: None, overview_debug: None, #[cfg(feature = "developer-webhooks-transport")] developer_events: None, updates: None, absence: None, notifications: None, toast: None, hardware: None, monitor_inputs: None, input_reply: None, setup: None, setup_reply: None, setup_draft_ready: false, display: None, display_read: None, display_check_available: false, display_groups: None, display_group_configured: false, display_group_clear_allowed: false, saver_offer: None, effect: None, effect_draft: None, tune: None, tune_connection: None, tune_draft: None, tune_draft_revision: None, tune_reply: None, camera_listing: None, camera_status: None, camera_test_reply: None, camera_selection_ready: false, shade: None, shortcuts: None, shortcuts_editable: false, oled_scope: None, oled_can_enable_protection: false, oled_rules: None, oled_apps: None, oled_app_status: None, oled_capture_pending: false, background: None, startup: None, tray_close_editable: false, settings: None
    }
}

// A one-item mailbox, not a queue: newer projections supersede blocked writes.
struct Latest<T> {
    state: Mutex<(Option<T>, Option<T>, Option<T>, bool)>,
    changed: Condvar,
}

impl<T> Default for Latest<T> {
    fn default() -> Self {
        Self { state: Mutex::new((None, None, None, false)), changed: Condvar::new() }
    }
}

impl<T> Latest<T> {
    fn replace(&self, value: T) {
        if let Ok(mut state) = self.state.lock() {
            if !state.3 {
                state.0 = Some(value);
                self.changed.notify_one();
            }
        }
    }

    fn priority(&self, value: T) {
        if let Ok(mut state) = self.state.lock() {
            if !state.3 { state.1 = Some(value); self.changed.notify_one(); }
        }
    }

    fn transient(&self, value: T) {
        if let Ok(mut state) = self.state.lock() {
            if !state.3 { state.2 = Some(value); self.changed.notify_one(); }
        }
    }

    fn wait_next(&self) -> Option<T> {
        let mut state = self.changed.wait_while(self.state.lock().ok()?, |(next, priority, transient, closed)|
            next.is_none() && priority.is_none() && transient.is_none() && !*closed).ok()?;
        state.1.take().or_else(|| state.2.take()).or_else(|| state.0.take())
    }

    fn clear(&self) {
        if let Ok(mut state) = self.state.lock() { state.0 = None; state.2 = None; }
    }

    fn close(&self) {
        if let Ok(mut state) = self.state.lock() {
            *state = (None, None, None, true);
            self.changed.notify_one();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ViewEdge { generation: u64, epoch: u64, focused: bool, tick: u64 }

impl ViewEdge {
    fn write(self, mut output: impl Write) -> io::Result<()> {
        let mut bytes = [0; 26];
        bytes[0] = b'F';
        bytes[1..9].copy_from_slice(&self.generation.to_le_bytes());
        bytes[9..17].copy_from_slice(&self.epoch.to_le_bytes());
        bytes[17] = u8::from(self.focused);
        bytes[18..].copy_from_slice(&self.tick.to_le_bytes());
        output.write_all(&bytes)?;
        output.flush()
    }

    fn read(mut input: impl Read) -> io::Result<Self> {
        let mut tag = [0];
        input.read_exact(&mut tag)?;
        if tag != [b'F'] { return Err(io::ErrorKind::InvalidData.into()); }
        Self::read_payload(input)
    }

    fn read_payload(mut input: impl Read) -> io::Result<Self> {
        let mut bytes = [0; 25];
        input.read_exact(&mut bytes)?;
        let generation = u64::from_le_bytes(bytes[..8].try_into().expect("fixed header"));
        let epoch = u64::from_le_bytes(bytes[8..16].try_into().expect("fixed header"));
        if generation == 0 || epoch == 0 || epoch > u64::MAX / 2 || bytes[16] > 1 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Self { generation, epoch, focused: bytes[16] == 1, tick: u64::from_le_bytes(bytes[17..].try_into().expect("fixed header")) })
    }
}

#[derive(Clone, Copy)]
struct AdvisoryWake { hook: HWINEVENTHOOK, thread: u32, message: u32, pending: bool, ticket: u64 }

thread_local! {
    static FOREGROUND_WAKE: Cell<Option<AdvisoryWake>> = const { Cell::new(None) };
    static FOREGROUND_TICKET: std::cell::RefCell<Option<Arc<AtomicU64>>> = const { std::cell::RefCell::new(None) };
}

unsafe extern "system" fn on_foreground(
    hook: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32,
) {
    FOREGROUND_WAKE.with(|slot| {
        if let Some(mut wake) = slot.get().filter(|wake| wake.hook == hook) {
            // The owner counts every native foreground transition even when
            // its queue already has an advisory wake. No event HWND is trusted.
            wake.ticket = if wake.ticket == 0 { 0 } else { wake.ticket.checked_add(1).unwrap_or(0) };
            FOREGROUND_TICKET.with(|ticket| {
                if let Some(ticket) = &*ticket.borrow() { ticket.store(wake.ticket, Ordering::Release); }
            });
            if !wake.pending {
                wake.pending = unsafe { PostThreadMessageW(wake.thread, wake.message, 0, 0) != 0 };
            }
            slot.set(Some(wake));
        }
    });
}

struct ForegroundWake(HWINEVENTHOOK, Arc<AtomicU64>);

impl ForegroundWake {
    fn install(thread: u32, message: u32) -> Option<Self> {
        let hook = unsafe { SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND,
            std::ptr::null_mut(), Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT) };
        if hook.is_null() { return None; }
        FOREGROUND_WAKE.with(|slot| slot.set(Some(AdvisoryWake { hook, thread, message, pending: false, ticket: 1 })));
        let ticket = Arc::new(AtomicU64::new(1));
        FOREGROUND_TICKET.with(|slot| *slot.borrow_mut() = Some(ticket.clone()));
        Some(Self(hook, ticket))
    }

    fn ticket(&self) -> Option<u64> {
        FOREGROUND_WAKE.with(|slot| slot.get()
            .filter(|wake| wake.hook == self.0 && wake.ticket != 0).map(|wake| wake.ticket))
    }

    fn rearm(&self) {
        FOREGROUND_WAKE.with(|slot| {
            if let Some(mut wake) = slot.get().filter(|wake| wake.hook == self.0) {
                wake.pending = false;
                slot.set(Some(wake));
            }
        });
    }
}

impl Drop for ForegroundWake {
    fn drop(&mut self) {
        FOREGROUND_WAKE.with(|slot| {
            if slot.get().is_some_and(|wake| wake.hook == self.0) { slot.set(None); }
        });
        self.1.store(0, Ordering::Release);
        FOREGROUND_TICKET.with(|slot| slot.borrow_mut().take());
        unsafe { UnhookWinEvent(self.0); }
    }
}

enum HostPush {
    Status(Projection),
    Close(close_wire::Token, close_wire::Response),
    Effect(crate::effect_preview::Report),
}

struct Projection {
    epoch: u64,
    serial: u64,
    snapshot: Snapshot,
}

#[derive(Default)]
struct ProjectionCursor {
    last: Option<Projection>,
    sequence: u64,
}

impl ProjectionCursor {
    fn stage(&mut self, epoch: u64, snapshot: Snapshot, dropped: u64) -> Option<Projection> {
        if self.last.as_ref().is_some_and(|last| {
            last.epoch == epoch && last.serial > dropped && last.snapshot == snapshot
        }) {
            return None;
        }
        self.sequence = self.sequence.checked_add(1)?;
        let projection = Projection { epoch, serial: self.sequence, snapshot };
        self.last = Some(Projection { epoch, serial: self.sequence, snapshot: projection.snapshot.clone() });
        Some(projection)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FocusProof {
    scope: (u64, u64),
    ticket: u64,
}

impl FocusProof {
    pub(crate) fn scope(&self) -> (u64, u64) { self.scope }
}

#[cfg(test)]
impl FocusProof {
    pub(crate) fn fixture(scope: (u64, u64), ticket: u64) -> Self { Self { scope, ticket } }
}

#[derive(Default)]
struct FocusAge(Cell<Option<(FocusProof, std::time::Instant)>>);

impl FocusAge {
    fn observe(&self, current: Option<FocusProof>, now: std::time::Instant) {
        match (self.0.get(), current) {
            (Some((before, _)), Some(now)) if before == now => {}
            (_, Some(proof)) => self.0.set(Some((proof, now))),
            (_, None) => self.0.set(None),
        }
    }

    fn ready_at(&self, scope: (u64, u64), minimum: std::time::Duration) -> Option<std::time::Instant> {
        let (proof, observed) = self.0.get()?;
        (proof.scope == scope).then(|| observed + minimum)
    }

    fn held(&self, scope: (u64, u64), now: std::time::Instant, minimum: std::time::Duration) -> Option<FocusProof> {
        self.0.get().filter(|(proof, observed)| proof.scope == scope &&
            now.checked_duration_since(*observed).is_some_and(|age| age >= minimum)).map(|(proof, _)| proof)
    }
}

pub(crate) struct PreviewLease {
    proof: FocusProof,
    exit_epoch: u64,
    active: Arc<AtomicBool>,
}

impl PreviewLease {
    pub fn new(proof: FocusProof, exit_epoch: u64) -> Self {
        Self { proof, exit_epoch, active: Arc::new(AtomicBool::new(true)) }
    }

    pub fn guard(&self, native: crate::alerts::PreviewGuard, deadline: std::time::Instant) -> crate::alerts::PreviewGuard {
        let active = self.active.clone();
        Arc::new(move || active.load(Ordering::Acquire) && native() && std::time::Instant::now() < deadline
            && active.load(Ordering::Acquire))
    }

    pub fn valid(&self, exit_epoch: u64, authorized: impl FnOnce(FocusProof) -> bool) -> bool {
        self.exit_epoch == exit_epoch && authorized(self.proof)
    }

    pub fn cancel_for(slot: &mut Option<Self>, proof: FocusProof) -> bool {
        if slot.as_ref().is_some_and(|lease| lease.proof != proof) { return false; }
        slot.take();
        true
    }
}

impl Drop for PreviewLease {
    fn drop(&mut self) { self.active.store(false, Ordering::Release); }
}

#[cfg(test)]
#[test]
fn preview_cancel_is_owned_and_does_not_wait_for_settings_commit() {
    let proof = FocusProof { scope: (2, 4), ticket: 5 };
    let mut lease = Some(PreviewLease::new(proof, 7));
    let guard = lease.as_ref().unwrap().guard(Arc::new(|| true), std::time::Instant::now() + std::time::Duration::from_secs(5));
    assert!(guard());
    assert!(!PreviewLease::cancel_for(&mut lease, FocusProof { ticket: 6, ..proof }));
    assert!(guard());
    // Independent of the preference writer and revision; only the original
    // native lease proof participates. The native thread observes this even
    // if an unrelated settings worker is still busy.
    assert!(PreviewLease::cancel_for(&mut lease, proof));
    assert!(!guard());
    assert!(PreviewLease::cancel_for(&mut lease, proof));
}

#[derive(Default)]
struct SettingsMailbox {
    last_id: u64,
    settings: Option<settings_wire::Request>,
    cancel: Option<settings_wire::Request>,
}

impl SettingsMailbox {
    fn queue(&mut self, request: settings_wire::Request, generation: u64) -> bool {
        if request.generation != generation || request.id <= self.last_id { return false; }
        let slot = if matches!(request.edit, settings_wire::Edit::Preview(settings_wire::PreviewAction::Cancel)) {
            &mut self.cancel
        } else {
            &mut self.settings
        };
        if slot.is_some() { return false; }
        *slot = Some(request);
        self.last_id = request.id;
        true
    }
}

#[derive(Default)]
struct PreviewCancelWatermark(Option<(u64, u64)>);

impl PreviewCancelWatermark {
    fn record(&mut self, request: settings_wire::Request) {
        if self.0.is_none_or(|(_, id)| request.id > id) {
            self.0 = Some((request.focus_epoch, request.id));
        }
    }

    fn allows_start(&self, request: settings_wire::Request) -> bool {
        self.0.is_none_or(|(epoch, id)| epoch != request.focus_epoch || request.id > id)
    }
}

#[cfg(test)]
#[test]
fn newer_cancel_suppresses_an_older_buffered_preview_start_but_not_a_new_one() {
    let start = settings_wire::Request { generation: 1, focus_epoch: 2, id: 3, expected_revision: [0;32],
        edit: settings_wire::Edit::Preview(settings_wire::PreviewAction::Start) };
    let cancel = settings_wire::Request { id: 4,
        edit: settings_wire::Edit::Preview(settings_wire::PreviewAction::Cancel), ..start };
    let mut inbox = SettingsMailbox::default();
    assert!(inbox.queue(start, 1));
    assert!(inbox.queue(cancel, 1));
    let mut watermark = PreviewCancelWatermark::default();
    watermark.record(inbox.cancel.take().unwrap());
    assert!(!watermark.allows_start(inbox.settings.take().unwrap()));
    assert!(watermark.allows_start(settings_wire::Request { id: 5, ..start }));
}

#[cfg(test)]
#[test]
fn consecutive_settings_and_preview_cancel_packets_have_independent_slots() {
    let request = settings_wire::Request { generation: 1, focus_epoch: 2, id: 3, expected_revision: [0;32],
        edit: settings_wire::Edit::NotificationTheme(false) };
    let cancel = settings_wire::Request { id: 4,
        edit: settings_wire::Edit::Preview(settings_wire::PreviewAction::Cancel), ..request };
    let mut bytes = Vec::new();
    request.write(&mut bytes).unwrap();
    cancel.write(&mut bytes).unwrap();
    let mut bytes = std::io::Cursor::new(bytes);
    let mut inbox = SettingsMailbox::default();
    assert!(inbox.queue(settings_wire::Request::read(&mut bytes).unwrap(), 1));
    assert!(inbox.queue(settings_wire::Request::read(&mut bytes).unwrap(), 1));
    assert_eq!(inbox.cancel.take(), Some(cancel));
    assert_eq!(inbox.settings.take(), Some(request));
    assert!(!inbox.queue(cancel, 1), "replayed cancel must not overwrite a later response");
}

#[cfg(test)]
#[test]
fn preview_cancel_during_native_probe_blocks_dispatch() {
    let proof = FocusProof { scope: (2, 4), ticket: 5 };
    let lease = PreviewLease::new(proof, 7);
    let active = lease.active.clone();
    let guard = lease.guard(Arc::new(move || {
        active.store(false, Ordering::Release);
        true
    }), std::time::Instant::now() + std::time::Duration::from_secs(5));
    assert!(!guard());
}

pub(crate) enum Disconnect { Exited, Wait(std::time::Instant), Force }

fn disconnect_after_wait(wait: u32, until: impl FnOnce() -> Option<std::time::Instant>) -> Disconnect {
    match wait {
        WAIT_OBJECT_0 => Disconnect::Exited,
        WAIT_TIMEOUT => until().map_or(Disconnect::Force, Disconnect::Wait),
        _ => Disconnect::Force,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TunePage {
    sequence: u64,
    focus: u64,
    active: bool,
}

impl TunePage {
    const PREFIX: u8 = b'J';
    const STARTUP_PREFIX: u8 = b'K';
    const WAKE_PREFIX: u8 = b'Y';
    #[cfg(feature = "developer-webhooks-transport")]
    const DEVELOPER_PREFIX: u8 = b'Z';

    fn read(mut input: impl Read) -> io::Result<Self> {
        let mut packet = [0; 17];
        input.read_exact(&mut packet)?;
        let sequence = u64::from_le_bytes(packet[0..8].try_into().expect("bounded Tune frame"));
        let focus = u64::from_le_bytes(packet[8..16].try_into().expect("bounded Tune frame"));
        let active = match packet[16] { 0 => false, 1 => true, _ => return Err(io::ErrorKind::InvalidData.into()) };
        if sequence == 0 || focus == 0 { return Err(io::ErrorKind::InvalidData.into()); }
        Ok(Self { sequence, focus, active })
    }

    fn write(self, out: impl Write) -> io::Result<()> { self.write_tag(Self::PREFIX, out) }

    fn write_tag(self, tag: u8, mut out: impl Write) -> io::Result<()> {
        let mut packet = [0; 18];
        packet[0] = tag;
        packet[1..9].copy_from_slice(&self.sequence.to_le_bytes());
        packet[9..17].copy_from_slice(&self.focus.to_le_bytes());
        packet[17] = u8::from(self.active);
        out.write_all(&packet)
    }

    fn permits(self, ticket: (u64, u64), focus: u64, close_generation: u64) -> bool {
        self.active && self.sequence == ticket.0 && self.focus == focus && close_generation == ticket.1
    }
}

pub(crate) struct ViewProcess {
    process: Arc<OwnedHandle>,
    named_cancel: Option<crate::view_peer::Cancel>,
    lifetime_job: Option<OwnedHandle>,
    status: Arc<AtomicU8>,
    started: std::time::Instant,
    desired_focus: Arc<AtomicU64>,
    root_window: Arc<AtomicUsize>,
    verified_since: FocusAge,
    generation: u64,
    foreground_wake: Option<ForegroundWake>,
    projected: ProjectionCursor,
    dropped_projection: Arc<AtomicU64>,
    newest: Arc<Latest<HostPush>>,
    close_requests: Arc<Mutex<Option<close_wire::Packet>>>,
    close_generation: Arc<AtomicU64>,
    tune_page: Arc<Mutex<Option<TunePage>>>,
    startup_page: Arc<Mutex<Option<TunePage>>>,
    wake_page: Arc<Mutex<Option<TunePage>>>,
    #[cfg(feature = "developer-webhooks-transport")]
    developer_page: Arc<Mutex<Option<TunePage>>>,
    #[cfg(feature = "developer-webhooks-transport")]
    developer_inbox: Arc<Mutex<(u64, Option<crate::developer_view_wire::Request>)>>,
    close_flow: close_wire::CloseFlow,
    quick_quit_guard: Option<([u8; 32], crate::alerts::PreviewGuard)>,
    pending_leaving: Option<close_wire::Token>,
    released_order: Arc<AtomicU64>,
    reap_release_until: Option<std::time::Instant>,
    // Keep this open until owner shutdown. Its EOF closes the renderer.
    lifetime: Option<File>,
    theme_inbox: Arc<Mutex<theme_wire::Inbox>>,
    theme_reply: Option<theme_wire::Reply>,
    theme_revoked: bool,
    pending_theme: Option<(theme_wire::Request, FocusProof, u64)>,
    settings_inbox: Arc<Mutex<SettingsMailbox>>,
    settings_reply: Option<settings_wire::Reply>,
    preview_reply: Option<settings_wire::Reply>,
    preview_cancel: PreviewCancelWatermark,
}

fn launch(headless: bool) -> io::Result<(ViewProcess, File)> {
    let exe: Vec<u16> = std::env::current_exe()?.as_os_str().encode_wide().chain([0]).collect();
    let (mut process, mut send, mut recv, mut job) = (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
    // C++ returns ownership of the process and the two parent-only stream
    // endpoints. The allowlist supersedes implicit handle inheritance.
    let result = unsafe { ps_start_readonly_view(exe.as_ptr(), &mut process, &mut send, &mut recv, &mut job, i32::from(headless)) };
    if result != 0 {
        return Err(io::Error::from_raw_os_error(result as i32));
    }
    unsafe {
        Ok((ViewProcess {
                process: Arc::new(OwnedHandle::from_raw_handle(process)),
                named_cancel: None,
                lifetime_job: Some(OwnedHandle::from_raw_handle(job)),
                lifetime: Some(File::from_raw_handle(send)),
                theme_inbox: Arc::default(), theme_reply: None, theme_revoked: false, pending_theme: None,
                settings_inbox: Arc::default(), settings_reply: None, preview_reply: None, preview_cancel: PreviewCancelWatermark::default(),
                status: Arc::new(AtomicU8::new(0)),
                started: std::time::Instant::now(),
                desired_focus: Arc::new(AtomicU64::new(0)),
            root_window: Arc::new(AtomicUsize::new(0)),
            verified_since: FocusAge::default(),
                generation: 0,
                foreground_wake: None,
                projected: ProjectionCursor::default(),
            dropped_projection: Arc::new(AtomicU64::new(0)),
                newest: Arc::new(Latest::default()),
                close_requests: Arc::default(), close_generation: Arc::default(), tune_page: Arc::default(), startup_page: Arc::default(), wake_page: Arc::default(),
                #[cfg(feature = "developer-webhooks-transport")]
                developer_page: Arc::default(),
                #[cfg(feature = "developer-webhooks-transport")]
                developer_inbox: Arc::default(),
                close_flow: close_wire::CloseFlow::new(0), quick_quit_guard: None,
                pending_leaving: None,
                released_order: Arc::default(), reap_release_until: None,
            },
            File::from_raw_handle(recv)))
    }
}

pub(crate) enum Readiness {
    Pending(std::time::Instant),
    Ready,
    Disconnected,
    Failed,
}

fn read_ready(input: &mut impl Read) -> io::Result<()> {
    let mut ack = [0];
    input.read_exact(&mut ack)?;
    if ack == [1] {
        Ok(())
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

fn finish_bootstrap(status: &AtomicU8, ready: bool, elapsed: std::time::Duration) {
    let terminal = if ready && elapsed < STARTUP_BUDGET { 1 } else { 2 };
    let _ = status.compare_exchange(0, terminal, Ordering::Release, Ordering::Relaxed);
}

fn owned_root(process: &OwnedHandle, root: HWND) -> bool {
    let mut pid = 0;
    unsafe {
        !root.is_null() && GetAncestor(root, GA_ROOT) == root &&
            GetWindowThreadProcessId(root, &mut pid) != 0 &&
            pid == GetProcessId(process.as_raw_handle()) && ps_view_same_session(pid) != 0
    }
}

// Only return an asynchronous Windows show command; never grant focus,
// even when the application making the Open request is allowed to activate.
fn restore_command(current: bool, owned: bool, live: bool, local: bool, iconic: bool, visible: bool)
    -> Option<i32>
{
    if !(current && owned && live && local) { return None; }
    if iconic { Some(SW_RESTORE) }
    else if !visible { Some(SW_SHOW) }
    else { None }
}

fn verified_foreground(process: &OwnedHandle, hwnd: usize) -> bool {
    let root = hwnd as HWND;
    unsafe {
        !root.is_null() && GetForegroundWindow() == root && owned_root(process, root) &&
            IsWindowVisible(root) != 0 && IsIconic(root) == 0 && ps_local_session() &&
            WaitForSingleObject(process.as_raw_handle(), 0) == WAIT_TIMEOUT && GetForegroundWindow() == root
    }
}

impl ViewProcess {
    pub fn spawn(owner_thread: u32, wake_message: u32) -> io::Result<Self> {
        static GENERATION: AtomicU64 = AtomicU64::new(1);
        let generation = GENERATION.fetch_add(1, Ordering::Relaxed);
        if generation == 0 { return Err(io::ErrorKind::Other.into()); }
        let started = std::time::Instant::now();
        let (process, job, pending) = crate::view_peer::launch(false)?;
        let mut session = Self {
            process,
            named_cancel: Some(pending.cancel()),
            lifetime_job: Some(job),
            status: Arc::new(AtomicU8::new(0)),
            started,
            desired_focus: Arc::new(AtomicU64::new(0)),
            root_window: Arc::new(AtomicUsize::new(0)),
            verified_since: FocusAge::default(),
            generation,
            foreground_wake: None,
            projected: ProjectionCursor::default(),
            dropped_projection: Arc::new(AtomicU64::new(0)),
            newest: Arc::new(Latest::default()),
            close_requests: Arc::default(), close_generation: Arc::default(), tune_page: Arc::default(), startup_page: Arc::default(), wake_page: Arc::default(),
                #[cfg(feature = "developer-webhooks-transport")]
                developer_page: Arc::default(),
                #[cfg(feature = "developer-webhooks-transport")]
                developer_inbox: Arc::default(),
            close_flow: close_wire::CloseFlow::new(generation), quick_quit_guard: None,
            pending_leaving: None,
            released_order: Arc::default(), reap_release_until: None,
            lifetime: None,
            theme_inbox: Arc::default(), theme_reply: None, theme_revoked: false, pending_theme: None,
                settings_inbox: Arc::default(), settings_reply: None, preview_reply: None, preview_cancel: PreviewCancelWatermark::default(),
        };
        let child = session.process.clone();
        let newest = session.newest.clone();
        let dropped_projection = session.dropped_projection.clone();
        let status = session.status.clone();
        let focus = session.desired_focus.clone();
        let root_window = session.root_window.clone();
        let theme_inbox = session.theme_inbox.clone();
        let settings_inbox = session.settings_inbox.clone();
        let close_requests = session.close_requests.clone();
        let close_generation = session.close_generation.clone();
        let tune_page = session.tune_page.clone();
        let startup_page = session.startup_page.clone();
        let wake_page = session.wake_page.clone();
        #[cfg(feature = "developer-webhooks-transport")]
        let developer_page = session.developer_page.clone();
        #[cfg(feature = "developer-webhooks-transport")]
        let developer_inbox = session.developer_inbox.clone();
        let released_order = session.released_order.clone();
        let wake = move || unsafe { PostThreadMessageW(owner_thread, wake_message, 0, 0); };
        let receiver = std::thread::Builder::new().name("presense-view-recv".into()).spawn(move || {
            let setup = (|| -> io::Result<crate::view_peer::Stream> {
                let mut pipe = pending.accept(&child)?;
                let root = owner_bootstrap(&mut pipe, generation)?;
                if !owned_root(&child, root as HWND) { return Err(io::ErrorKind::PermissionDenied.into()); }
                root_window.store(root, Ordering::Release);
                let mut out = pipe.clone();
                let cancel = pipe.cancel();
                let writer_status = status.clone();
                let writer_focus = focus.clone();
                let writer_root = root_window.clone();
                let writer_child = child.clone();
                // Bounded pending-state replacement, and the pipe writer never
                // runs on the Win32 owner. The stream is obtained only after
                // mutual exact-peer Hello and locked/remote gates passed.
                std::thread::Builder::new().name("presense-view-push".into()).spawn(move || {
                    let mut drop_wake_epoch = 0;
                    while let Some(message) = newest.wait_next() {
                        let Projection { epoch, serial, snapshot } = match message {
                            HostPush::Status(projection) => projection,
                            HostPush::Effect(report) => {
                                let valid = writer_status.load(Ordering::Acquire) == 1 &&
                                    writer_focus.load(Ordering::Acquire) == ((report.focus_epoch << 1) | 1) &&
                                    verified_foreground(&writer_child, writer_root.load(Ordering::Acquire));
                                if valid && report.write(&mut out, generation).is_err() {
                                    let _ = writer_status.compare_exchange(1, 3, Ordering::Release, Ordering::Relaxed);
                                    cancel.signal();
                                    wake();
                                    break;
                                }
                                continue;
                            }
                            HostPush::Close(token, answer) => {
                                if writer_status.load(Ordering::Acquire) != 1 ||
                                    unsafe { WaitForSingleObject(writer_child.as_raw_handle(), 0) } != WAIT_TIMEOUT ||
                                    close_wire::write_reply(&mut out, token, answer).is_err()
                                {
                                    let _ = writer_status.compare_exchange(1, 3, Ordering::Release, Ordering::Relaxed);
                                    cancel.signal();
                                    wake();
                                    break;
                                }
                                if answer == close_wire::Response::Release {
                                    released_order.store(token.order, Ordering::Release);
                                    wake();
                                }
                                continue;
                            }
                        };
                        if writer_status.load(Ordering::Acquire) != 1 ||
                            writer_focus.load(Ordering::Acquire) != ((epoch << 1) | 1) ||
                            !verified_foreground(&writer_child, writer_root.load(Ordering::Acquire))
                        {
                            dropped_projection.store(serial, Ordering::Release);
                            // One advisory wake per epoch, not a retry timer.
                            // Later failures stay marked unsent; the next actual
                            // native focus/owner event can safely retry them.
                            if drop_wake_epoch != epoch {
                                drop_wake_epoch = epoch;
                                wake();
                            }
                            continue;
                        }
                        if write_projection(&mut out, generation, epoch, &snapshot).is_err() {
                            let _ = writer_status.compare_exchange(1, 3, Ordering::Release, Ordering::Relaxed);
                            cancel.signal();
                            wake();
                            break;
                        }
                    }
                })?;
                Ok(pipe)
            })();
            finish_bootstrap(&status, setup.is_ok(), started.elapsed());
            wake();
            let Ok(mut pipe) = setup else { return; };
            if status.load(Ordering::Acquire) != 1 { return; }
            loop {
                let mut tag = [0];
                if pipe.read_exact(&mut tag).is_err() { break; }
                if tag[0] == theme_wire::TAG {
                    let Ok(request) = theme_wire::Request::read(std::io::Cursor::new(tag).chain(&mut pipe)) else { break; };
                    if !theme_inbox.lock().is_ok_and(|mut inbox| inbox.queue(request, generation)) { break; }
                    wake();
                    continue;
                }
                if tag[0] == settings_wire::TAG {
                    let Ok(request) = settings_wire::Request::read(std::io::Cursor::new(tag).chain(&mut pipe)) else { break; };
                    let Ok(mut inbox) = settings_inbox.lock() else { break; };
                    if !inbox.queue(request, generation) { break; }
                    drop(inbox);
                    wake();
                    continue;
                }
                #[cfg(feature = "developer-webhooks-transport")]
                if tag[0] == crate::developer_view_wire::TAG {
                    let Ok(request) = crate::developer_view_wire::Request::read(std::io::Cursor::new(tag).chain(&mut pipe)) else { break; };
                    let Ok(mut inbox) = developer_inbox.lock() else { break; };
                    if request.scope.generation != generation || request.id <= inbox.0 || inbox.1.is_some() { break; }
                    inbox.0 = request.id;
                    inbox.1 = Some(request);
                    drop(inbox);
                    wake();
                    continue;
                }
                #[cfg(feature = "developer-webhooks-transport")]
                if tag == [TunePage::DEVELOPER_PREFIX] {
                    let Ok(page) = TunePage::read(&mut pipe) else { break; };
                    let Ok(mut last) = developer_page.lock() else { break; };
                    if last.is_some_and(|previous| page.sequence <= previous.sequence) { break; }
                    *last = Some(page);
                    drop(last);
                    wake();
                    continue;
                }
                if tag == [close_wire::CLOSE_TAG] {
                    let Ok(packet) = close_wire::Packet::read(std::io::Cursor::new(tag).chain(&mut pipe), generation) else { break; };
                    let Ok(mut next) = close_requests.lock() else { break; };
                    if next.is_some() { break; }
                    *next = Some(packet);
                    close_generation.fetch_add(1, Ordering::AcqRel);
                    drop(next);
                    wake();
                    continue;
                }
                if tag == [TunePage::PREFIX] || tag == [TunePage::STARTUP_PREFIX] || tag == [TunePage::WAKE_PREFIX] {
                    let Ok(page) = TunePage::read(&mut pipe) else { break; };
                    let pane = if tag == [TunePage::STARTUP_PREFIX] { &startup_page }
                        else if tag == [TunePage::WAKE_PREFIX] { &wake_page } else { &tune_page };
                    let Ok(mut last) = pane.lock() else { break; };
                    if last.is_some_and(|previous| page.sequence <= previous.sequence) { break; }
                    *last = Some(page);
                    drop(last);
                    wake();
                    continue;
                }
                #[cfg(debug_assertions)]
                if tag == [b'L'] {
                    let Ok((epoch, elapsed)) = read_presented(&mut pipe) else { break; };
                    crate::app::resident::focus_probe("split-focus-presented",
                        format_args!("epoch={epoch} view_edge_to_swap_us={elapsed}"));
                    continue;
                }
                if tag != [b'F'] { break; }
                let Ok(edge) = ViewEdge::read_payload(&mut pipe) else { break; };
                if edge.generation != generation { break; }
                if accept_focus(&focus, edge) {
                    #[cfg(debug_assertions)]
                    crate::app::resident::focus_probe("split-focus-edge", format_args!("focus={} child_to_owner_us={}",
                        edge.focused, unsafe { ps_view_ticks() }.saturating_sub(edge.tick)));
                    wake();
                }
            }
            let _ = status.compare_exchange(1, 3, Ordering::Release, Ordering::Relaxed);
            pipe.cancel().signal();
            wake();
        });
        if receiver.is_err() { session.cancel(); }
        else { session.foreground_wake = ForegroundWake::install(owner_thread, wake_message); }
        Ok(session)
    }

    /// Best-effort restore for an existing authenticated renderer. The caller
    /// consumes an ordinary Open request, not permission to force foreground.
    pub fn restore_window(&self) {
        let Ok(close) = self.close_requests.try_lock() else { return; };
        let serial = self.close_generation.load(Ordering::Acquire);
        let current = || self.generation != 0 && self.status.load(Ordering::Acquire) == 1
            && close.is_none() && self.pending_leaving.is_none() && self.close_allows_new_work()
            && self.close_generation.load(Ordering::Acquire) == serial;
        if !current() { return; }
        let root = self.root_window.load(Ordering::Acquire) as HWND;
        let exact = || self.root_window.load(Ordering::Acquire) == root as usize && owned_root(&self.process, root);
        let live = || unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) } == WAIT_TIMEOUT;
        let local = || unsafe { ps_local_session() };
        if !exact() || !live() || !local() { return; }
        let command = restore_command(current(), exact(), live(), local(),
            unsafe { IsIconic(root) != 0 }, unsafe { IsWindowVisible(root) != 0 });
        if let Some(command) = command {
            if current() && exact() && live() && local() {
                unsafe { ShowWindowAsync(root, command); }
            }
        }
    }

    /// Rendering subscription only; never authorize configuration or approval.
    pub fn foreground_ticket(&self) -> Option<(u64, u64)> {
        self.foreground_wake.as_ref()?.ticket().map(|ticket| (self.generation, ticket))
    }

    pub fn external_foreground_target(&self) -> Option<crate::view_oled_rules::ForegroundTarget> {
        use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        const PROCESS_SYNCHRONIZE: u32 = 0x0010_0000;
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_null() || self.root_window.load(Ordering::Acquire) == hwnd as usize
            || !unsafe { ps_local_session() } { return None; }
        let mut pid = 0;
        if unsafe { GetWindowThreadProcessId(hwnd, &mut pid) } == 0
            || pid == unsafe { GetCurrentProcessId() } || pid == unsafe { GetProcessId(self.process.as_raw_handle()) } {
            return None;
        }
        let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid) };
        if raw.is_null() { return None; }
        let process = unsafe { OwnedHandle::from_raw_handle(raw) };
        let (mut still, before) = (0, unsafe { GetForegroundWindow() });
        let verified = unsafe { before == hwnd && GetWindowThreadProcessId(hwnd, &mut still) != 0 && still == pid
            && WaitForSingleObject(process.as_raw_handle(), 0) == WAIT_TIMEOUT };
        verified.then_some(crate::view_oled_rules::ForegroundTarget { window: hwnd as usize, pid, process })
    }

    pub fn rearm_foreground_wake(&self) {
        if let Some(wake) = &self.foreground_wake { wake.rearm(); }
    }

    pub fn foreground_scope(&self) -> Option<(u64, u64)> {
        let packed = self.desired_focus.load(Ordering::Acquire);
        let current = (self.status.load(Ordering::Acquire) == 1 && packed & 1 == 1
            && verified_foreground(&self.process, self.root_window.load(Ordering::Acquire)))
            .then_some((self.generation, packed >> 1));
        let proof = current.and_then(|scope| self.foreground_wake.as_ref()
            .and_then(ForegroundWake::ticket).map(|ticket| FocusProof { scope, ticket }));
        self.verified_since.observe(proof, std::time::Instant::now());
        current
    }

    /// Separate from the advisory child focus signal. A native focus transition
    /// resets this dwell even if the owner observes the same child epoch and HWND.
    pub fn focus_ready_at(&self, expected: (u64, u64)) -> Option<std::time::Instant> {
        if self.foreground_scope() != Some(expected) { return None; }
        self.verified_since.ready_at(expected, std::time::Duration::from_millis(150))
    }

    pub fn theme_focus_proof(&self, expected: (u64, u64)) -> Option<FocusProof> {
        if self.foreground_scope() != Some(expected) { return None; }
        self.verified_since.held(expected, std::time::Instant::now(), std::time::Duration::from_millis(150))
    }

    pub fn theme_focus_still_valid(&self, proof: FocusProof) -> bool {
        self.theme_focus_proof(proof.scope) == Some(proof)
    }

    pub fn preview_guard(&self, proof: FocusProof) -> Option<crate::alerts::PreviewGuard> {
        if !self.theme_focus_still_valid(proof) { return None; }
        let native_ticket = self.foreground_wake.as_ref()?.1.clone();
        let focus = self.desired_focus.clone();
        let root = self.root_window.clone();
        let status = self.status.clone();
        let child = self.process.clone();
        Some(Arc::new(move || {
            status.load(Ordering::Acquire) == 1
                && focus.load(Ordering::Acquire) == ((proof.scope.1 << 1) | 1)
                && verified_foreground(&child, root.load(Ordering::Acquire))
                && native_ticket.load(Ordering::Acquire) == proof.ticket
        }))
    }

    pub fn setup_health_guard(&self, proof: FocusProof) -> Option<crate::alerts::PreviewGuard> {
        if !self.accepts_theme() || !self.close_allows_new_work() { return None; }
        let close = self.close_generation.clone();
        let current_close = close.load(Ordering::Acquire);
        if self.close_requests.lock().ok()?.is_some() { return None; }
        let focus = self.preview_guard(proof)?;
        // The pipe reader records a close before the resident consumes it.
        // Child focus alone cannot admit a new grant during that interval.
        Some(Arc::new(move || focus() && close.load(Ordering::Acquire) == current_close))
    }

    pub fn tune_page_ticket(&self, proof: FocusProof) -> Option<(u64, u64)> {
        if !self.accepts_theme() || !self.close_allows_new_work() || !self.theme_focus_still_valid(proof) {
            return None;
        }
        let pending_close = self.close_requests.lock().ok()?;
        if pending_close.is_some() { return None; }
        let page = self.tune_page.lock().ok()?.as_ref().copied()?;
        let ticket = (page.sequence, self.close_generation.load(Ordering::Acquire));
        drop(pending_close);
        (page.active && page.focus == proof.scope.1).then_some(ticket)
    }

    pub fn tune_page_guard(&self, proof: FocusProof, ticket: (u64, u64)) -> Option<crate::alerts::PreviewGuard> {
        if self.tune_page_ticket(proof) != Some(ticket) { return None; }
        let foreground = self.preview_guard(proof)?;
        let page = self.tune_page.clone();
        let close = self.close_generation.clone();
        Some(Arc::new(move || foreground()
            && page.lock().is_ok_and(|page| page.is_some_and(|page|
                page.permits(ticket, proof.scope.1, close.load(Ordering::Acquire))))))
    }

    pub fn startup_page_ticket(&self, proof: FocusProof) -> Option<(u64, u64)> {
        if !self.accepts_theme() || !self.close_allows_new_work() || !self.theme_focus_still_valid(proof) {
            return None;
        }
        let pending_close = self.close_requests.lock().ok()?;
        if pending_close.is_some() { return None; }
        let page = self.startup_page.lock().ok()?.as_ref().copied()?;
        let ticket = (page.sequence, self.close_generation.load(Ordering::Acquire));
        drop(pending_close);
        (page.active && page.focus == proof.scope.1).then_some(ticket)
    }

    pub fn startup_page_guard(&self, proof: FocusProof, ticket: (u64, u64)) -> Option<crate::alerts::PreviewGuard> {
        if self.startup_page_ticket(proof) != Some(ticket) { return None; }
        let foreground = self.preview_guard(proof)?;
        let page = self.startup_page.clone();
        let close = self.close_generation.clone();
        Some(Arc::new(move || foreground()
            && page.lock().is_ok_and(|page| page.is_some_and(|page|
                page.permits(ticket, proof.scope.1, close.load(Ordering::Acquire))))))
    }


    pub fn wake_page_ticket(&self, proof: FocusProof) -> Option<(u64, u64)> {
        if !self.accepts_theme() || !self.close_allows_new_work() || !self.theme_focus_still_valid(proof) {
            return None;
        }
        let pending_close = self.close_requests.lock().ok()?;
        if pending_close.is_some() { return None; }
        let page = self.wake_page.lock().ok()?.as_ref().copied()?;
        let ticket = (page.sequence, self.close_generation.load(Ordering::Acquire));
        drop(pending_close);
        (page.active && page.focus == proof.scope.1).then_some(ticket)
    }

    pub fn wake_page_guard(&self, proof: FocusProof, ticket: (u64, u64)) -> Option<crate::alerts::PreviewGuard> {
        if self.wake_page_ticket(proof) != Some(ticket) { return None; }
        let foreground = self.preview_guard(proof)?;
        let page = self.wake_page.clone();
        let close = self.close_generation.clone();
        Some(Arc::new(move || foreground()
            && page.lock().is_ok_and(|page| page.is_some_and(|page|
                page.permits(ticket, proof.scope.1, close.load(Ordering::Acquire))))))
    }

    #[cfg(feature = "developer-webhooks-transport")]
    pub(crate) fn take_developer(&self) -> Option<crate::developer_view_wire::Request> {
        self.developer_inbox.lock().ok()?.1.take()
    }

    #[cfg(feature = "developer-webhooks-transport")]
    pub(crate) fn developer_scope(&self) -> Option<(crate::developer_view_wire::Scope, crate::alerts::PreviewGuard)> {
        let focus = self.theme_focus_proof(self.foreground_scope()?)?;
        let pane = (*self.developer_page.lock().ok()?).filter(|page| page.active && page.focus == focus.scope.1)?;
        // Common descendant proof verifies exact current foreground HWND,
        // native focus ticket, process, pending close and original view epoch.
        let base = self.setup_health_guard(focus)?;
        let pages = self.developer_page.clone();
        let guard: crate::alerts::PreviewGuard = Arc::new(move || base()
            && crate::owner::active()
            && pages.lock().is_ok_and(|page| *page == Some(pane)));
        if !guard() { return None; }
        Some((crate::developer_view_wire::Scope { generation: focus.scope.0, focus: focus.scope.1, pane: pane.sequence }, guard))
    }

    pub fn revoke_theme(&mut self) { self.theme_revoked = true; }

    pub fn accepts_theme(&self) -> bool { !self.theme_revoked && !self.close_flow.departing(std::time::Instant::now()) }

    pub fn take_settings(&self) -> Option<settings_wire::Request> {
        self.settings_inbox.lock().ok()?.settings.take()
    }

    pub fn effect_replied(&self, request: settings_wire::Request, strip: Option<crate::effect_preview::Strip>) {
        if request.generation == self.generation {
            self.newest.transient(HostPush::Effect(crate::effect_preview::Report {
                focus_epoch: request.focus_epoch, request: request.id, strip,
            }));
        }
    }

    pub fn take_preview_cancel(&self) -> Option<settings_wire::Request> {
        self.settings_inbox.lock().ok()?.cancel.take()
    }

    pub fn settings_replied(&mut self, request: settings_wire::Request, persisted: Option<settings_wire::Persisted>) {
        self.settings_result(request, persisted.ok_or(String::new()));
    }

    pub fn settings_result(&mut self, request: settings_wire::Request, result: Result<settings_wire::Persisted, String>) {
        if request.generation == self.generation {
            let shortcut_issue = match (request.edit, &result) {
                (settings_wire::Edit::Shortcut(_), Err(reason)) => settings_wire::ShortcutIssue::classify(reason),
                _ => None,
            };
            settings_wire::remember(&mut self.settings_reply, settings_wire::Reply {
                request: request.id, epoch: request.focus_epoch, persisted: result.ok(), preview: None, shortcut_issue,
            });
        }
    }

    pub fn take_theme(&self) -> Option<theme_wire::Request> {
        self.theme_inbox.lock().ok()?.take_raw()
    }

    pub fn record_preview_cancel(&mut self, request: settings_wire::Request) {
        if request.generation == self.generation { self.preview_cancel.record(request); }
    }

    pub fn allows_preview_start(&self, request: settings_wire::Request) -> bool {
        request.generation == self.generation && self.preview_cancel.allows_start(request)
    }

    pub fn preview_replied(&mut self, request: settings_wire::Request, preview: Option<bool>) {
        if request.generation == self.generation {
            settings_wire::remember(&mut self.preview_reply, settings_wire::Reply {
                request: request.id, epoch: request.focus_epoch, persisted: None, preview, shortcut_issue: None,
            });
        }
    }

    pub fn capture_theme(&mut self, request: theme_wire::Request, proof: FocusProof, exit_epoch: u64) {
        self.pending_theme = Some((request, proof, exit_epoch));
    }

    pub fn current_theme_proof(&self, request_id: u64, exit_epoch: u64) -> bool {
        self.accepts_theme() && self.pending_theme.is_some_and(|(request, proof, accepted_at)| {
            request.id == request_id && accepted_at == exit_epoch && self.theme_focus_still_valid(proof)
        })
    }

    pub fn theme_replied(&mut self, request: theme_wire::Request, result: Result<u64, String>) {
        if self.pending_theme.is_some_and(|(running, _, _)| running.id == request.id) { self.pending_theme = None; }
        theme_wire::remember_reply(&mut self.theme_reply, theme_wire::Reply {
            request: request.id, scope_epoch: request.focus_epoch, persisted_revision: result.ok(),
        });
    }

    pub fn finish_theme_reply(&mut self, request: u64, result: Result<u64, String>) {
        if let Some((pending, _, _)) = self.pending_theme.filter(|(pending, _, _)| pending.id == request) {
            self.theme_replied(pending, result);
        }
    }

    pub fn foreground_projection(&mut self, subscription: Option<(u64, u64)>, snapshot: impl FnOnce() -> Snapshot) -> bool {
        let scope = self.foreground_scope().filter(|current| Some(*current) == subscription
            && !self.close_flow.departing(std::time::Instant::now()));
        let Some((_, epoch)) = scope else {
            self.projected.last = None;
            self.newest.clear();
            return false;
        };
        let mut snapshot = snapshot();
        snapshot.reply = self.theme_reply.filter(|reply| reply.scope_epoch == epoch);
        let reply = self.settings_reply.filter(|reply| reply.epoch == epoch);
        if let Some(absence) = &mut snapshot.absence { absence.reply = reply; }
        if let Some(oled) = &mut snapshot.oled_scope { oled.reply = reply; }
        if let Some(groups) = &mut snapshot.display_groups { groups.reply = reply; }
        if let Some(notification) = &mut snapshot.notifications {
            notification.scope.reply = reply;
            notification.preview_reply = self.preview_reply.filter(|reply| reply.epoch == epoch);
        }
        snapshot.theme_writable = self.accepts_theme() && snapshot.theme.is_some();
        if let Some(next) = self.projected.stage(epoch, snapshot, self.dropped_projection.load(Ordering::Acquire)) {
            self.newest.replace(HostPush::Status(next));
        }
        true
    }

    pub fn close_waits_for_theme(&self) -> bool { self.pending_theme.is_some() }

    pub fn close_allows_new_work(&self) -> bool {
        !self.close_flow.blocks_new_work(std::time::Instant::now())
    }

    pub fn quick_quit(&mut self, request: settings_wire::Request, proof: Option<FocusProof>, cancel_start: impl FnOnce()) {
        let token = close_wire::Token { generation: request.generation, order: request.id };
        let current = proof.filter(|_| self.close_allows_new_work()).and_then(|proof| self.preview_guard(proof));
        if let Some(current) = current.filter(|guard| guard()) {
            if self.close_flow.request_explicit_quit(token, std::time::Instant::now(), cancel_start) {
                self.quick_quit_guard = Some((request.expected_revision, current));
                return;
            }
        }
        self.newest.priority(HostPush::Close(token, close_wire::Response::Deny));
    }

    pub fn poll_close(&mut self, gate: close_wire::Gate, now: std::time::Instant, revision: Option<[u8; 32]>) -> Option<std::time::Instant> {
        self.take_close();
        if let Some(token) = self.close_flow.expire_explicit_permit(now) {
            self.quick_quit_guard = None;
            self.pending_leaving = None;
            self.newest.priority(HostPush::Close(token, close_wire::Response::Deny));
            return None;
        }
        if let Some(token) = self.close_flow.explicit_quit() {
            if !self.close_flow.departing(now) && !self.quick_quit_guard.as_ref().is_some_and(|(expected, guard)| revision == Some(*expected) && guard()) {
                self.close_flow.revoke_close();
                self.quick_quit_guard = None;
                self.pending_leaving = None;
                self.newest.priority(HostPush::Close(token, close_wire::Response::Deny));
                return None;
            }
        }
        if let Some(token) = self.pending_leaving.take() {
            let live = unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) } == WAIT_TIMEOUT
                && self.status.load(Ordering::Acquire) == 1;
            let accepted = self.close_flow.acknowledged_close(token, now, gate, live);
            if accepted { self.newest.clear(); }
            else if self.close_flow.explicit_quit().is_some() {
                self.close_flow.revoke_close();
                self.quick_quit_guard = None;
            }
            self.newest.priority(HostPush::Close(token,
                if accepted { close_wire::Response::Release } else { close_wire::Response::Deny }));
        }
        if let Some((token, answer)) = self.close_flow.advance(now, gate) {
            if answer != close_wire::Response::Hold {
                self.newest.priority(HostPush::Close(token, answer));
            }
        }
        self.close_flow.deadline()
    }

    pub fn take_close(&mut self) {
        let incoming = self.close_requests.lock().ok().and_then(|mut slot| slot.take());
        match incoming {
            Some(close_wire::Packet::Ask(token)) => {
                if !self.close_flow.request(token, std::time::Instant::now()) {
                    self.newest.priority(HostPush::Close(token, close_wire::Response::Deny));
                }
            }
            Some(close_wire::Packet::Leaving(token)) => { self.pending_leaving = Some(token); }
            None => {}
        }
    }

    pub fn reaped_close(&mut self, actual_tray: bool) -> Result<close_wire::Gone, std::time::Instant> {
        if !self.has_exited() { return Ok(close_wire::Gone::Ignore); }
        let now = std::time::Instant::now();
        let seen = self.released_order.load(Ordering::Acquire);
        if (!actual_tray || self.close_flow.explicit_quit().is_some()) && self.close_flow.waiting_for_release(now, seen) {
            let until = *self.reap_release_until.get_or_insert(now + std::time::Duration::from_millis(100));
            if now < until { return Err(until); }
        }
        Ok(self.close_flow.reaped(self.generation, actual_tray, now, Some(seen).filter(|order| *order != 0)))
    }

    pub fn readiness(&self, now: std::time::Instant) -> Readiness {
        match self.status.load(Ordering::Acquire) {
            1 => Readiness::Ready,
            2 => Readiness::Failed,
            3 => Readiness::Disconnected,
            _ if self.has_exited() => Readiness::Failed,
            _ => match (self.started + STARTUP_BUDGET).checked_duration_since(now) {
                Some(remaining) if !remaining.is_zero() => Readiness::Pending(self.started + STARTUP_BUDGET),
                _ => Readiness::Failed,
            },
        }
    }

    pub fn disconnected(&mut self, now: std::time::Instant) -> Disconnect {
        let wait = unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) };
        disconnect_after_wait(wait, || {
            let observed = self.released_order.load(Ordering::Acquire);
            if let Some(until) = self.close_flow.natural_exit_until(now, observed) { return Some(until); }
            // EOF may race the writer publishing a successful Release. Await
            // that receipt briefly; an unconfirmed send cannot authorize Quit.
            if self.close_flow.waiting_for_release(now, observed) {
                let deadline = *self.reap_release_until.get_or_insert(now + std::time::Duration::from_millis(100));
                if now < deadline { return Some(deadline); }
            }
            None
        })
    }

    pub fn cancel(&mut self) {
        // A successful process signal always wins over escalation. In the
        // race after this check, preserve a natural reap if termination refuses
        // and the process now proves it has already exited.
        let wait = unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) };
        if wait == WAIT_OBJECT_0 { return; }
        let forced = wait == WAIT_TIMEOUT && unsafe { TerminateProcess(self.process.as_raw_handle(), 1) } != 0;
        if !forced && self.has_exited() { return; }
        self.close_flow.revoke_close();
        let _ = self.status.fetch_update(Ordering::Release, Ordering::Relaxed, |s| Some(if s == 3 { 3 } else { 2 }));
        self.newest.close();
        if let Some(cancel) = &self.named_cancel { cancel.signal(); }
        self.foreground_wake.take();
        self.lifetime.take();
        self.lifetime_job.take();
    }

    pub fn process_handle(&self) -> HANDLE {
        self.process.as_raw_handle()
    }

    pub fn has_exited(&self) -> bool {
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) == WAIT_OBJECT_0 }
    }
}

impl View {
    fn request_settings(&mut self, revision: [u8; 32], edit: settings_wire::Edit) {
        let Some(id) = self.request_id.checked_add(1) else { return; };
        let request = settings_wire::Request {
            generation: self.generation, focus_epoch: self.focus_epoch, id, expected_revision: revision, edit,
        };
        if self.outgoing.request(ChildPacket::Settings(request)) {
            self.request_id = id;
            if edit == settings_wire::Edit::EffectPreview {
                let budget = std::time::Duration::from_secs(4);
                self.effect_pending = Some((request, std::time::Instant::now() + budget));
                self.effects_feedback = "Building preview.";
                self.effect_playing = None;
                self.view_context.request_repaint_after(budget);
            } else if matches!(edit, settings_wire::Edit::Preview(_)) {
                self.pending_preview = Some(request);
                self.preview_feedback = "Updating preview.";
            } else {
                self.pending_settings = Some(request);
                self.settings_feedback = match edit {
                    settings_wire::Edit::CheckDisplayStatus => "Checking displays and screensaver.",
                    settings_wire::Edit::DisplayGroup(_) => "Checking the active displays and saving the group.",
                    settings_wire::Edit::OledScreensDiscover => "Finding eligible displays.",
                    settings_wire::Edit::SwitchInput(_) => "Preparing to switch the monitor input.",
                    settings_wire::Edit::ScanInput(_) | settings_wire::Edit::ScanDiscoveredMonitor(_) => "Checking the monitor's available inputs.",
                    settings_wire::Edit::DiscoverInputMonitors => "Finding connected monitors.",
                    settings_wire::Edit::AssignInput(_) => "Saving the input selection.",
                    settings_wire::Edit::SetupDraft(_) => "Updating this Setup view.",
                    settings_wire::Edit::SetupCheck(_) => "Checking the selected bridge.",
                    settings_wire::Edit::TuneDraft(_) => "Updating the temporary Tune draft.",
                    settings_wire::Edit::DiscoverCameras => "Finding cameras.",
                    settings_wire::Edit::OledDiscoverApps => "Finding running apps.",
                    settings_wire::Edit::OledCaptureApp => "Waiting for the foreground app.",
                    settings_wire::Edit::VerifyCamera(_) => {
                        let budget = std::time::Duration::from_secs(8);
                        self.camera_test_result = None;
                        self.camera_test_deadline = Some(std::time::Instant::now() + budget);
                        self.view_context.request_repaint_after(budget);
                        "Testing the selected camera."
                    }

                    _ => "Saving.",
                };
            }
        }
    }
}

impl View {
    fn report_tune_page(&mut self, active: bool) {
        if self.focus_epoch == 0 { return; }
        if self.tune_page.is_some_and(|previous| previous.focus == self.focus_epoch && previous.active == active) { return; }
        let Some(sequence) = self.tune_page.map_or(Some(1), |previous| previous.sequence.checked_add(1)) else { return; };
        let page = TunePage { sequence, focus: self.focus_epoch, active };
        self.tune_page = Some(page);
        self.outgoing.tune_page(page);
    }
    fn report_startup_page(&mut self, active: bool) {
        if self.focus_epoch == 0 { return; }
        if self.startup_page.is_some_and(|previous| previous.focus == self.focus_epoch && previous.active == active) { return; }
        let Some(sequence) = self.startup_page.map_or(Some(1), |previous| previous.sequence.checked_add(1)) else { return; };
        let page = TunePage { sequence, focus: self.focus_epoch, active };
        self.startup_page = Some(page);
        self.outgoing.startup_page(page);
    }
    #[cfg(feature = "developer-webhooks-transport")]
    fn report_developer_page(&mut self, active: bool) {
        if !active {
            self.developer_pending = None;
            self.developer_input_error = false;
            self.developer_editor.retire();
        }
        if self.focus_epoch == 0 { return; }
        if self.developer_page.is_some_and(|previous| previous.focus == self.focus_epoch && previous.active == active) { return; }
        let Some(sequence) = self.developer_page.map_or(Some(1), |old| old.sequence.checked_add(1)) else { return; };
        let page = TunePage { sequence, focus: self.focus_epoch, active };
        self.developer_page = Some(page);
        self.outgoing.developer_page(page);
    }

    #[cfg(feature = "developer-webhooks-transport")]
    fn request_developer(&mut self, revision: u64, operation: crate::developer_view_wire::Operation) {
        use crate::{developer_settings::UiEdit, developer_view_wire::{Operation, Request, Scope}};
        let Some(page) = self.developer_page.filter(|page| page.active && page.focus == self.focus_epoch) else { return; };
        if self.developer_pending.is_some() || self.close_pending.is_some() { return; }
        if let Operation::Edit(UiEdit::ReplaceWebhook { exact_endpoint, allow_same_host, .. }) = &operation {
            if exact_endpoint.len() > 1024 || crate::developer_endpoint::Endpoint::parse(exact_endpoint, *allow_same_host).is_err() {
                self.developer_input_error = true;
                return;
            }
        }
        let Some(id) = self.request_id.checked_add(1) else { return; };
        let request = Request { scope: Scope { generation: self.generation, focus: page.focus, pane: page.sequence },
            id, revision, operation };
        if self.outgoing.request(ChildPacket::Developer(request)) {
            self.request_id = id;
            self.developer_input_error = false;
            let duration = std::time::Duration::from_secs(4);
            self.developer_pending = Some((id, std::time::Instant::now() + duration));
            self.view_context.request_repaint_after(duration);
        }
    }

    #[cfg(feature = "developer-webhooks-transport")]
    fn render_developer_events(&mut self, ui: &mut eframe::egui::Ui) {
        use crate::{developer_settings_view::Intent, developer_view_wire::{Feedback, Operation}};
        if self.section != Section::Developer {
            ui.label("Open Developer to configure event access or webhooks.");
            return;
        }
        let current = self.developer_page.filter(|page| page.active && page.focus == self.focus_epoch);
        let Some(view) = self.snapshot.developer_events.clone().filter(|view| current.is_some_and(|page| page.sequence == view.pane)) else {
            self.developer_editor.retire();
            ui.label("Bring this window to the foreground to configure Developer Events.");
            return;
        };
        if self.developer_pending.is_some_and(|(id, until)| view.request >= id || std::time::Instant::now() >= until) {
            self.developer_pending = None;
        }
        let available = self.developer_pending.is_none() && self.close_pending.is_none();
        if self.developer_input_error {
            ui.label("That destination wasn't accepted. Enter an HTTPS URL, or choose the same-computer option for a numeric HTTP loopback URL.");
        }
        match view.feedback {
            Feedback::Closed | Feedback::Unavailable if view.revision == 0 || view.feedback == Feedback::Unavailable => {
                if view.feedback == Feedback::Unavailable { ui.label("The private Developer Settings couldn't be verified."); }
                if ui.add_enabled(available, eframe::egui::Button::new("Configure Developer Events")).clicked() {
                    self.request_developer(0, Operation::Open);
                }
            }
            Feedback::Checking | Feedback::Saving => { ui.label("Checking private Developer Settings…"); }
            Feedback::Review => {
                self.developer_editor.retire();
                crate::developer_settings_view::review_summary(ui, &view.snapshot());
                ui.label("Saving won't send a test event. Previous event access closes; stop and start monitoring to use the new settings.");
                if let Some(ticket) = view.review {
                    ui.horizontal(|ui| {
                        if ui.add_enabled(available, eframe::egui::Button::new("Save Developer Events settings")).clicked() {
                            self.request_developer(view.revision, Operation::Confirm(ticket));
                        }
                        if ui.add_enabled(available, eframe::egui::Button::new("Cancel review")).clicked() {
                            self.request_developer(view.revision, Operation::Discard);
                        }
                    });
                }
            }
            _ => {
                if view.feedback == Feedback::Conflict { ui.label("Developer Settings changed or the last edit was refused. Review the current values."); }
                if view.feedback == Feedback::Saved { ui.label("Saved. Stop and start monitoring to apply Developer Events."); }
                let mut pending = None;
                self.developer_editor.show(ui, &view.snapshot(), view.changed, available, |intent| pending = Some(intent));
                if let Some(intent) = pending {
                    let (revision, operation) = match intent {
                        Intent::Edit { revision, operation } => (revision, Operation::Edit(operation)),
                        Intent::Review { revision } => (revision, Operation::Review),
                        Intent::Discard { revision } => (revision, Operation::Discard),
                    };
                    self.request_developer(revision, operation);
                }
            }
        }
    }

    fn report_wake_page(&mut self, active: bool) {
        if self.focus_epoch == 0 { return; }
        if self.wake_page.is_some_and(|previous| previous.focus == self.focus_epoch && previous.active == active) { return; }
        let Some(sequence) = self.wake_page.map_or(Some(1), |previous| previous.sequence.checked_add(1)) else { return; };
        let page = TunePage { sequence, focus: self.focus_epoch, active };
        self.wake_page = Some(page);
        self.outgoing.wake_page(page);
    }
}

impl View {
    fn quick_anchor(&mut self, ui: &mut eframe::egui::Ui, destination: crate::app::quick_access::Destination) {
        self.settings_find.anchor(ui, &mut self.quick_jump, destination);
    }

    fn overview_navigation(&mut self, ui: &mut eframe::egui::Ui, focused: bool, compact: bool) {
        let (summary, current) = self.sidebar_cache.display(focused, self.focus_epoch);
        let before = self.section;
        let link = split_navigation(ui, summary, current, compact, &mut self.section, &mut self.quick_jump);
        if link.clicked() || before != self.section { self.reset_quick_navigation(); }
    }

    fn quick_navigate(&mut self, destination: crate::app::quick_access::Destination) {
        use crate::app::quick_access::Destination;
        self.section = match destination {
            Destination::Overview => Section::All,
            Destination::Camera => Section::Camera,
            Destination::About | Destination::Monitoring | Destination::Display |
            Destination::Media | Destination::Power => Section::General,
            Destination::Notifications => Section::Notifications,
            Destination::Background => Section::Background,
            Destination::Shortcuts => Section::Shortcuts,
            Destination::Developer => Section::Developer,
            Destination::Oled | Destination::Inputs | Destination::Hdr => Section::Monitors,
        };
        self.quick_jump = Some(destination);
        self.reset_quick_navigation();
    }

    fn reset_quick_navigation(&mut self) {
        self.settings_find.clear();
        self.about.end_visit();
        self.recorder.cancel();
        self.shade_open = false;
        self.effect_playing = None;
        self.effect_pending = None;
        self.effects_feedback = "";
    }

    fn monitoring_button(&mut self, ui: &mut eframe::egui::Ui, focused: bool,
        placement: crate::app::quick_access::MonitorPlacement)
    {
        use crate::app::quick_access;
        let (summary, fresh) = self.sidebar_cache.display(focused, self.focus_epoch);
        let Some(summary) = summary else { return; };
        if !placement.shows(summary.monitoring) { return; }
        let hints = self.snapshot.quick_hints.as_ref().filter(|_| fresh);
        let current = hints.and_then(|h| h.lifecycle)
            .filter(|life| life.monitoring == Some(summary.monitoring));
        let enabled = current.is_some() && self.pending_settings.is_none() && self.close_pending.is_none();
        if matches!(placement, quick_access::MonitorPlacement::Overview)
            && summary.monitoring == quick_access::MonitorState::Stopped && current.is_none() && fresh
        {
            if crate::app::action(ui, "Set up radar") {
                self.section = Section::Devices;
                self.quick_jump = None;
                self.reset_quick_navigation();
            }
            return;
        }
        if quick_access::monitoring_action(ui, summary.monitoring, enabled,
            hints.and_then(|h| h.monitor.as_deref()), quick_access::MonitorPlacement::reviews_start(summary.monitoring))
        {
            if let Some(life) = current {
                self.request_settings(life.revision, settings_wire::Edit::QuickAccess(
                    quick_access::Intent::Monitoring(summary.monitoring)));
            }
        }
    }

    fn overview_controls(&mut self, ui: &mut eframe::egui::Ui, header: eframe::egui::Rect, focused: bool) {
        use crate::app::{quick_access::{self, Destination}, settings_view::{MediaPatch, ProfileEdit}};
        use settings_wire::Edit;
        let (summary, fresh) = self.sidebar_cache.display(focused, self.focus_epoch);
        let current = self.snapshot.quick_hints.as_ref().filter(|_| fresh);
        let idle = self.pending_settings.is_none() && self.close_pending.is_none();
        let mut edit = None;
        let mut quit = None;
        let mut destination = None;
        quick_access::hero_controls(ui, header, |ui| {
            let Some(hints) = current else {
                if let Some(summary) = summary {
                    ui.weak(if summary.camera_on { "Camera checks on (last seen)" } else { "Camera checks off (last seen)" });
                }
                ui.weak("Focus Settings to use these controls.");
                return;
            };
            let camera = self.snapshot.absence.zip(self.snapshot.settings).filter(|_| current.is_some());
            let (changed, link) = quick_access::camera_row(ui, summary.map(|state| state.camera_on),
                idle && camera.is_some_and(|(scope, saved)| scope.writable && (saved.camera.selected || saved.camera.enabled)),
                current.and_then(|hints| hints.camera.as_deref()));
            if changed {
                if let Some((scope, saved)) = camera {
                    edit = Some((scope.revision, Edit::Profile(ProfileEdit::Camera(crate::app::camera_settings_view::PolicyPatch {
                        enabled: Some(!saved.camera.enabled), ..Default::default()
                    }))));
                }
            }
            if link { destination = Some(Destination::Camera); ui.close_menu(); }
            ui.separator();
                if let Some((scope, saved)) = self.snapshot.absence.zip(self.snapshot.settings) {
                    ui.horizontal_wrapped(|ui| {
                        if quick_access::toggle(ui, quick_access::away_media_label(saved.media.toggle), idle && scope.writable && (saved.media.available || saved.media.enabled), saved.media.enabled, hints.media.as_deref()) {
                            edit = Some((scope.revision, Edit::Profile(ProfileEdit::Media(MediaPatch {
                                enabled: Some(!saved.media.enabled), toggle: None, resume: None
                            }))));
                        }
                        if quick_access::settings_link(ui, Destination::Media) { destination = Some(Destination::Media); }
                    });
                }
                if let Some(hardware) = self.snapshot.hardware {
                    ui.horizontal_wrapped(|ui| {
                        let enabled = self.snapshot.oled_scope.is_some_and(|scope| scope.writable)
                            && idle && (hardware.oled_enabled || self.snapshot.oled_can_enable_protection);
                        let brightness = !hardware.oled_enabled && self.snapshot.oled_rules.as_ref()
                            .is_some_and(|rules| rules.needs_brightness);
                        if brightness {
                            ui.menu_button("OLED protection", |ui| {
                                ui.label("Changes brightness only on selected SDR screens. PresSense restores it when you return.");
                                if quick_access::input_button(ui, "Turn on OLED protection with brightness controls", enabled, hints.oled.as_deref()) {
                                    if let Some(scope) = self.snapshot.oled_scope {
                                        edit = Some((scope.revision, Edit::OledBrightnessEnable));
                                        ui.close_menu();
                                    }
                                }
                            });
                        } else if quick_access::toggle(ui, "OLED protection", enabled, hardware.oled_enabled, hints.oled.as_deref()) {
                            if let Some(scope) = self.snapshot.oled_scope {
                                let next = if hardware.oled_enabled { Edit::OledOff } else { Edit::OledSoftwareEnable };
                                edit = Some((scope.revision, next));
                            }
                        }
                        if quick_access::settings_link(ui, Destination::Oled) { destination = Some(Destination::Oled); }
                    });
                }
                if let Some(hdr) = &hints.hdr {
                    let can_act = idle && hints.lifecycle.is_some_and(|lifecycle| lifecycle.hdr.is_some());
                    let (toggle, follow, link) = quick_access::hdr_row(ui, hdr, can_act, hints.hdr_chord.as_deref());
                    if toggle || follow {
                        if let Some(life) = hints.lifecycle {
                            edit = Some((life.revision, Edit::QuickAccess(quick_access::Intent::Hdr { generation: hdr.generation, follow })));
                        }
                    }
                    if link { destination = Some(Destination::Hdr); ui.close_menu(); }
                }
                ui.horizontal(|ui| {
                    let title = self.snapshot.monitor_inputs.as_ref().map_or_else(|| "Monitor input".to_owned(),
                        |saved| crate::app::settings_view::counted_label("Monitor input", saved.rows.len()));
                    ui.menu_button(title, |ui| {
                        if let Some(saved) = &self.snapshot.monitor_inputs {
                            for row in &saved.rows {
                                for cycle in [false, true].into_iter().filter(|cycle| !*cycle || row.can_cycle) {
                                    let pick = crate::view_input::Select { epoch: saved.epoch, slot: row.slot, cycle };
                                    let Some(binding) = pick.binding() else { continue; };
                                    let label = if cycle { format!("Cycle inputs for {}", row.label) } else { format!("Switch to {}", row.label) };
                                    if quick_access::input_button(ui, &label, idle && saved.ready, hints.inputs[binding].as_deref()) {
                                        edit = Some(([0; 32], Edit::SwitchInput(pick)));
                                        ui.close_menu();
                                    }
                                }
                            }
                        }
                        if ui.button("Set up or manage monitor inputs").clicked() {
                            destination = Some(Destination::Inputs);
                            ui.close_menu();
                        }
                    });
                    if quick_access::settings_link(ui, Destination::Inputs) { destination = Some(Destination::Inputs); }
                });
                if let Some(lifecycle) = hints.lifecycle {
                    ui.separator();
                    ui.weak("Stops monitoring and restores owned changes.");
                    if quick_access::input_button(ui, "Quit PresSense", idle && lifecycle.quit, None) {
                        quit = Some(lifecycle.revision);
                        ui.close_menu();
                    }
                }
        });
        if let Some(revision) = quit {
            if let Some(order) = self.request_id.checked_add(1) {
                let token = close_wire::Token { generation: self.generation, order };
                let request = settings_wire::Request { generation: self.generation, focus_epoch: self.focus_epoch,
                    id: order, expected_revision: revision, edit: Edit::QuickAccess(quick_access::Intent::Quit) };
                if self.outgoing.request(ChildPacket::Settings(request)) {
                    self.request_id = order;
                    let budget = std::time::Duration::from_secs(4);
                    self.close_pending = Some((token, std::time::Instant::now() + budget));
                    self.close_feedback = "Finishing settings before quitting.";
                    self.view_context.request_repaint_after(budget);
                }
            }
        } else if let Some((revision, edit)) = edit {
            self.request_settings(revision, edit);
        }
        if let Some(destination) = destination { self.quick_navigate(destination); }
    }
}

impl Drop for ViewProcess {
    fn drop(&mut self) {
        self.newest.close();
        if let Some(cancel) = &self.named_cancel { cancel.signal(); }
        if !self.has_exited() {
            // Owner quit or startup failure only. This handle belongs to the
            // read-only app we launched and cannot affect any native devices.
            unsafe { TerminateProcess(self.process.as_raw_handle(), 1); }
        }
    }
}

#[derive(Default)]
struct Outgoing {
    queue: Mutex<(Option<ViewEdge>, Option<ChildPacket>, Option<ChildPacket>, bool)>,
    presented: Mutex<Option<(u64, u64)>>,
    close_packet: Mutex<Option<close_wire::Packet>>,
    tune_page: Mutex<Option<TunePage>>,
    startup_page: Mutex<Option<TunePage>>,
    wake_page: Mutex<Option<TunePage>>,
    #[cfg(feature = "developer-webhooks-transport")]
    developer_page: Mutex<Option<TunePage>>,
    ready: Condvar,
}

enum ChildPacket {
    Focus(ViewEdge), Theme(theme_wire::Request), Settings(settings_wire::Request), Presented(u64, u64),
    Close(close_wire::Packet), TunePage(TunePage), StartupPage(TunePage), WakePage(TunePage),
    #[cfg(feature = "developer-webhooks-transport")]
    DeveloperPage(TunePage),
    #[cfg(feature = "developer-webhooks-transport")]
    Developer(crate::developer_view_wire::Request),
}

impl ChildPacket {
    fn is_cancel(&self) -> bool {
        matches!(self, Self::Settings(r) if matches!(r.edit, settings_wire::Edit::Preview(settings_wire::PreviewAction::Cancel)))
    }

    fn request_epoch(&self) -> u64 {
        match self {
            Self::Focus(edge) => edge.epoch, Self::Theme(r) => r.focus_epoch, Self::Settings(r) => r.focus_epoch,
            Self::Presented(epoch, _) => *epoch, Self::TunePage(page) | Self::StartupPage(page) | Self::WakePage(page) => page.focus,
            Self::Close(_) => 0,
            #[cfg(feature = "developer-webhooks-transport")]
            Self::DeveloperPage(page) => page.focus,
            #[cfg(feature = "developer-webhooks-transport")]
            Self::Developer(request) => request.scope.focus,
        }
    }
}

impl Outgoing {
    fn focus(&self, edge: ViewEdge) {
        if let Ok(mut q) = self.queue.lock() {
            q.0 = Some(edge);
            if q.1.as_ref().is_some_and(|request| request.request_epoch() != edge.epoch) { q.1 = None; }
            if q.2.as_ref().is_some_and(|request| request.request_epoch() != edge.epoch) { q.2 = None; }
            self.ready.notify_one();
        }
    }

    fn request(&self, request: ChildPacket) -> bool {
        let Ok(mut q) = self.queue.lock() else { return false; };
        if q.3 { return false; }
        // An older save may already be queued. Preserve wire ID order and
        // reserve one cancellation slot even while that save is upstream.
        if request.is_cancel() {
            if q.2.is_some() { return false; }
            q.2 = Some(request);
        } else {
            if q.1.is_some() || q.2.is_some() { return false; }
            q.1 = Some(request);
        }
        self.ready.notify_one();
        true
    }

    fn close_packet(&self, packet: close_wire::Packet) -> bool {
        let Ok(queue) = self.queue.lock() else { return false; };
        let Ok(mut slot) = self.close_packet.lock() else { return false; };
        if queue.3 || slot.is_some() { return false; }
        *slot = Some(packet);
        self.ready.notify_one();
        true
    }

    fn tune_page(&self, page: TunePage) {
        if let Ok(queue) = self.queue.lock() {
            if queue.3 { return; }
            if let Ok(mut slot) = self.tune_page.lock() {
                *slot = Some(page);
                self.ready.notify_one();
            }
        }
    }

    fn startup_page(&self, page: TunePage) {
        if let Ok(queue) = self.queue.lock() {
            if queue.3 { return; }
            if let Ok(mut slot) = self.startup_page.lock() {
                *slot = Some(page);
                self.ready.notify_one();
            }
        }
    }

    #[cfg(feature = "developer-webhooks-transport")]
    fn developer_page(&self, page: TunePage) {
        if let Ok(mut queue) = self.queue.lock() {
            if queue.3 { return; }
            if !page.active && matches!(queue.1, Some(ChildPacket::Developer(_))) { queue.1.take(); }
            if let Ok(mut slot) = self.developer_page.lock() {
                *slot = Some(page);
                self.ready.notify_one();
            }
        }
    }

    fn no_developer_page(&self) -> bool {
        #[cfg(feature = "developer-webhooks-transport")]
        { self.developer_page.lock().is_ok_and(|slot| slot.is_none()) }
        #[cfg(not(feature = "developer-webhooks-transport"))]
        { true }
    }

    fn next_developer_page(&self) -> Option<ChildPacket> {
        #[cfg(feature = "developer-webhooks-transport")]
        { self.developer_page.lock().ok()?.take().map(ChildPacket::DeveloperPage) }
        #[cfg(not(feature = "developer-webhooks-transport"))]
        { None }
    }

    fn wake_page(&self, page: TunePage) {
        if let Ok(queue) = self.queue.lock() {
            if queue.3 { return; }
            if let Ok(mut slot) = self.wake_page.lock() {
                *slot = Some(page);
                self.ready.notify_one();
            }
        }
    }

    fn mark_presented(&self, edge: ViewEdge) {
        // Lock order matches next(); taking the queue before notifying avoids
        // losing the last mark while the writer enters its blocking wait.
        if let Ok(_q) = self.queue.lock() {
            if let Ok(mut slot) = self.presented.lock() {
                *slot = Some((edge.epoch, ticks().saturating_sub(edge.tick)));
                self.ready.notify_one();
            }
        }
    }

    fn next(&self) -> Option<ChildPacket> {
        let mut q = self.ready.wait_while(self.queue.lock().ok()?, |(focus, settings, cancel, closed)|
            focus.is_none() && settings.is_none() && cancel.is_none() && !*closed
                && self.presented.lock().is_ok_and(|slot| slot.is_none())
                && self.tune_page.lock().is_ok_and(|slot| slot.is_none())
                && self.startup_page.lock().is_ok_and(|slot| slot.is_none())
                && self.wake_page.lock().is_ok_and(|slot| slot.is_none())
                && self.no_developer_page()
                && self.close_packet.lock().is_ok_and(|slot| slot.is_none())).ok()?;
        if q.3 { return None; }
        q.0.take().map(ChildPacket::Focus)
            .or_else(|| self.tune_page.lock().ok()?.take().map(ChildPacket::TunePage))
            .or_else(|| self.startup_page.lock().ok()?.take().map(ChildPacket::StartupPage))
            .or_else(|| self.wake_page.lock().ok()?.take().map(ChildPacket::WakePage))
            .or_else(|| self.next_developer_page())
            .or_else(|| q.1.take()).or_else(|| q.2.take())
            .or_else(|| self.close_packet.lock().ok()?.take().map(ChildPacket::Close))
            .or_else(|| self.presented.lock().ok()?.take().map(|(epoch, micros)| ChildPacket::Presented(epoch, micros)))
    }

    fn close(&self) {
        if let Ok(mut q) = self.queue.lock() {
            *q = (None, None, None, true);
            self.ready.notify_one();
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Section {
    #[default]
    All,
    General,
    Camera,
    Devices,
    Notifications,
    Background,
    Monitors,
    Shortcuts,
    Effects,
    Tune,
    Developer,
}

fn split_navigation(
    ui: &mut eframe::egui::Ui, summary: Option<crate::app::quick_access::Summary>, current: bool,
    compact: bool, section: &mut Section, jump: &mut Option<crate::app::quick_access::Destination>,
) -> eframe::egui::Response {
    use crate::app::quick_access::{self, Destination};
    let mut tabs = |ui: &mut eframe::egui::Ui| {
        for (page, caption) in Section::MENU {
            if ui.selectable_value(section, page, caption).changed() { *jump = None; }
        }
    };
    if compact { ui.horizontal_wrapped(tabs); } else { tabs(ui); }
    ui.add_space(5.);
    let link = quick_access::monitor_status_link(ui, summary.map(|value| value.monitoring), current);
    if link.clicked() {
        *section = Section::All;
        *jump = Some(Destination::Overview);
    }
    link
}

#[test]
fn quick_presence_split_status_text_goes_to_overview_by_pointer_and_keyboard() {
    use crate::app::quick_access::{Destination, MonitorState, Summary, exercise_monitor_link};
    use eframe::egui;
    for compact in [false, true] {
        for keyboard in [false, true] {
            let ctx = egui::Context::default();
            let mut section = Section::Tune;
            let mut jump = None;
            let summary = Summary { monitoring: MonitorState::Paused, camera_on: false };
            exercise_monitor_link(keyboard, &ctx, |ctx|
                egui::CentralPanel::default().show(ctx, |ui|
                    split_navigation(ui, Some(summary), false, compact, &mut section, &mut jump)).inner);
            assert!(section == Section::All);
            assert_eq!(jump, Some(Destination::Overview));
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui|
                    split_navigation(ui, Some(summary), false, compact, &mut section, &mut jump));
            });
            let pos = |label| output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos),
                _ => None,
            }).unwrap_or_else(|| panic!("{label} not painted"));
            assert!(pos("Monitoring paused (last seen)").y > pos("Tune").y);
            assert!(pos("Monitoring paused (last seen)").y - pos("Tune").y < 65.);
        }
    }
}

impl Section {
    const MENU: [(Self, &'static str); 11] = [(Self::All, "Overview"), (Self::General, "General"), (Self::Camera, "Camera"), (Self::Devices, "Devices"),
        (Self::Notifications, "Notifications"), (Self::Background, "Background"), (Self::Monitors, "Monitors"), (Self::Shortcuts, "Shortcuts"), (Self::Effects, "Effects"), (Self::Tune, "Tune"), (Self::Developer, "Developer")];

    fn shows(self, page: Self) -> bool { self == Self::All || self == page }

    fn expand(self) -> Option<bool> { (self != Self::All).then_some(true) }
}

struct View {
    section: Section,
    quick_jump: Option<crate::app::quick_access::Destination>,
    settings_find: crate::app::settings_find::Finder,
    about: crate::app::about::About,
    sidebar_cache: crate::app::quick_access::SidebarCache,
    recorder: crate::shortcuts::Recorder,
    shade_open: bool,
    view_context: eframe::egui::Context,
    effects_feedback: &'static str,
    effect_draft: Option<([u8; 32], crate::app::effects_view::Draft)>,
    effect_pending: Option<(settings_wire::Request, std::time::Instant)>,
    effect_playing: Option<([u8; 32], std::time::Instant, crate::effect_preview::Strip)>,
    effect_result: Arc<Mutex<Option<crate::effect_preview::Report>>>,
    snapshot: Snapshot,
    pending: Arc<Mutex<Option<(u64, Snapshot)>>>,
    owner_closed: Arc<AtomicBool>,
    close_replies: Arc<Mutex<Option<(close_wire::Token, close_wire::Response)>>>,
    close_pending: Option<(close_wire::Token, std::time::Instant)>,
    close_approved: bool,
    close_feedback: &'static str,
    outgoing: Arc<Outgoing>,
    painted_theme: Option<(theme_wire::Theme, Option<eframe::egui::Theme>)>,
    pending_theme: Option<(theme_wire::Request, theme_wire::Committed)>,
    pending_settings: Option<settings_wire::Request>,
    camera_test_deadline: Option<std::time::Instant>,
    camera_test_result: Option<crate::view_camera::TestReply>,
    pending_preview: Option<settings_wire::Request>,
    preview_feedback: &'static str,
    timing_draft: Option<([u8; 32], crate::app::settings_view::PresenceTiming)>,
    notifications_draft: Option<([u8; 32], crate::alerts::Settings)>,
    settings_feedback: &'static str,
    request_id: u64,
    feedback: &'static str,
    _cancel: CancelOnDrop,
    generation: u64,
    focus: Option<bool>,
    focus_epoch: u64,
    presented_edge: Option<ViewEdge>,
    tune_page: Option<TunePage>,
    startup_page: Option<TunePage>,
    wake_page: Option<TunePage>,
    #[cfg(feature = "developer-webhooks-transport")]
    developer_page: Option<TunePage>,
    #[cfg(feature = "developer-webhooks-transport")]
    developer_editor: crate::developer_settings_view::Editor,
    #[cfg(feature = "developer-webhooks-transport")]
    developer_pending: Option<(u64, std::time::Instant)>,
    #[cfg(feature = "developer-webhooks-transport")]
    developer_input_error: bool,
    probe: bool,
}

impl Drop for View {
    fn drop(&mut self) { self.outgoing.close(); }
}

impl eframe::App for View {
    fn update(&mut self, ctx: &eframe::egui::Context, _: &mut eframe::Frame) {
        use eframe::egui;
        if self.owner_closed.load(Ordering::Acquire) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let closing = ctx.input(|input| input.viewport().close_requested());
        if self.close_approved { return; }
        if closing {
            self.report_tune_page(false);
            self.report_startup_page(false);
            self.report_wake_page(false);
            #[cfg(feature = "developer-webhooks-transport")]
            self.report_developer_page(false);
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.close_pending.is_none() {
                if let Some(order) = self.request_id.checked_add(1) {
                    let token = close_wire::Token { generation: self.generation, order };
                    if self.outgoing.close_packet(close_wire::Packet::Ask(token)) {
                        self.request_id = order;
                        let budget = std::time::Duration::from_secs(4);
                        self.close_pending = Some((token, std::time::Instant::now() + budget));
                        self.close_feedback = "Finishing settings before closing.";
                        ctx.request_repaint_after(budget);
                    }
                }
            }
        }
        if let Some((token, until)) = self.close_pending {
            let reply = self.close_replies.lock().ok().and_then(|mut slot| slot.take());
            match reply.filter(|(actual, _)| *actual == token).map(|(_, answer)| answer) {
                Some(close_wire::Response::Close) if std::time::Instant::now() < until => {
                    if self.outgoing.close_packet(close_wire::Packet::Leaving(token)) {
                        let budget = std::time::Duration::from_secs(4);
                        self.close_pending = Some((token, std::time::Instant::now() + budget));
                        ctx.request_repaint_after(budget);
                    } else {
                        self.close_pending = None;
                        self.close_feedback = "Settings stayed open. Try closing it again.";
                    }
                }
                Some(close_wire::Response::Release) if std::time::Instant::now() < until => {
                    self.close_approved = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
                Some(close_wire::Response::Deny) => {
                    self.close_pending = None;
                    self.close_feedback = "Settings stayed open. Finish or cancel the current change before closing.";
                }
                _ if std::time::Instant::now() >= until => {
                    self.close_pending = None;
                    self.close_feedback = "Settings stayed open. Try closing it again.";
                }
                _ => {}
            }
        }
        let focused = ctx.input(|input| input.viewport().focused.unwrap_or(input.focused)
            && !input.viewport().minimized.unwrap_or(false));
        if self.focus != Some(focused) {
            self.focus_epoch += 1;
            self.focus = Some(focused);
            self.snapshot = waiting();
            self.recorder.cancel();
            self.shade_open = false;
            self.effect_pending = None;
            self.effect_draft = None;
            self.effect_playing = None;
            self.effects_feedback = "";
            self.pending_theme = None;
            self.pending_settings = None;
            self.pending_preview = None;
            self.preview_feedback = "";
            self.timing_draft = None;
            self.notifications_draft = None;
            self.settings_feedback = "";
            self.feedback = "";
            let edge = ViewEdge { generation: self.generation, epoch: self.focus_epoch, focused, tick: ticks() };
            self.outgoing.focus(edge);
            self.presented_edge = (self.probe && edge.tick != 0 && focused).then_some(edge);
        }
        let offered = self.pending.lock().ok().and_then(|mut value| value.take());
        if let Some(next) = offered.and_then(|packet|
            accept_sidebar_projection(focused, self.focus_epoch, crate::app::range_blip::monotonic_ms(),
                packet, &mut self.sidebar_cache))
        {
            self.snapshot = next;
        }
        if let Some(committed) = self.snapshot.theme {
            let style = (committed.theme, ctx.system_theme());
            if self.painted_theme != Some(style) {
                self.painted_theme = Some(style);
                crate::app::paint_view_appearance(ctx, committed.theme);
            }
            if let (Some(reply), Some((pending, before))) = (self.snapshot.reply, self.pending_theme) {
                if reply.matches(pending, before, committed) {
                    self.pending_theme = None;
                    self.feedback = if reply.persisted_revision.is_some() { "Theme saved." } else { "Theme not changed. Try again." };
                }
            }
        }
        if let Some((request, deadline)) = self.effect_pending {
            let result = self.effect_result.lock().ok().and_then(|mut slot| slot.take());
            let now = std::time::Instant::now();
            if let Some(result) = result.filter(|value| crate::effect_preview::before_deadline(now, deadline)
                && value.request == request.id && value.focus_epoch == request.focus_epoch
                && value.focus_epoch == self.focus_epoch && focused
                && self.snapshot.absence.is_some_and(|scope| scope.revision == request.expected_revision))
            {
                self.effect_pending = None;
                self.effects_feedback = if result.strip.is_some() { "" } else { "Preview unavailable. Try again." };
                self.effect_playing = result.strip.map(|strip| (request.expected_revision, std::time::Instant::now(), strip));
            } else if !crate::effect_preview::before_deadline(now, deadline) {
                self.effect_pending = None;
                self.effects_feedback = "Preview unavailable. Try again.";
            }
        }
        if let Some(pending) = self.pending_settings {
            let scope = match pending.edit {
                settings_wire::Edit::QuickAccess(_) => {
                    if let Some(reply) = self.snapshot.quick_hints.as_ref().and_then(|quick| quick.reply)
                        .filter(|reply| reply.request == pending.id && reply.epoch == pending.focus_epoch) {
                        self.pending_settings = None;
                        self.settings_feedback = if reply.admitted { "" } else { "Monitoring action was not available. Try again." };
                    }
                    None
                }
                settings_wire::Edit::PrepareSleep(_) | settings_wire::Edit::ConfirmSleep(_)
                | settings_wire::Edit::CheckWakeRoute { .. } | settings_wire::Edit::ConfirmWakeContinuity { .. } => None,
                settings_wire::Edit::Profile(_) | settings_wire::Edit::SaveSystemSaver(_) | settings_wire::Edit::EffectDraft(_) | settings_wire::Edit::SelectCamera(_) => self.snapshot.absence,
                settings_wire::Edit::VerifyCamera(_) => {
                    if self.camera_test_deadline.take_if(|deadline| std::time::Instant::now() >= *deadline).is_some() {
                        self.pending_settings = None;
                        self.settings_feedback = crate::view_camera::TestOutcome::TimedOut.message();
                    } else if let Some(reply) = self.snapshot.camera_test_reply.filter(|reply|
                        self.snapshot.absence.is_some_and(|scope| reply.matches(pending, scope.revision))) {
                        self.pending_settings = None;
                        self.settings_feedback = "";
                        self.camera_test_result = Some(reply);
                        self.camera_test_deadline = None;
                    }
                    None
                }
                settings_wire::Edit::DiscoverCameras => {
                    if let Some(status) = self.snapshot.camera_status.filter(|reply|
                        reply.request == pending.id && reply.epoch == pending.focus_epoch) {
                        self.pending_settings = None;
                        self.settings_feedback = if status.success { "" } else { "Cameras couldnâ€™t be listed. Try again." };
                    }
                    None
                }
                settings_wire::Edit::EffectPreview => None,
                settings_wire::Edit::TuneConnection(intent) => {
                    if let Some(reply) = self.snapshot.tune_connection.and_then(|state| state.reply).filter(|reply|
                        reply.request == pending.id && reply.focus == pending.focus_epoch) {
                        self.pending_settings = None;
                        self.settings_feedback = if reply.accepted {
                            match intent.action {
                                crate::view_tune_connection::Action::Connect => "Waiting for a verified radar report.",
                                crate::view_tune_connection::Action::Disconnect => "Disconnecting verified preview.",
                                crate::view_tune_connection::Action::Capture(_) => "Get into position and hold still for the capture.",
                                crate::view_tune_connection::Action::Fit => "Verified comparison fitted. No settings have changed.",
                                crate::view_tune_connection::Action::StartHoldout => "Preparing an independent holdout. No settings have changed.",
                                crate::view_tune_connection::Action::AdvanceHoldout(_) => "Holdout advance requested.",
                                crate::view_tune_connection::Action::CancelHoldout => "Holdout cancellation requested.",
                                crate::view_tune_connection::Action::OfferRemoval => "Review removal of the saved learned fields before confirming.",
                                crate::view_tune_connection::Action::ConfirmRemoval(_) => "Checking and removing the saved learned fields.",
                                crate::view_tune_connection::Action::OfferApply => "Review the learned draft save before confirming.",
                                crate::view_tune_connection::Action::ConfirmApply(_) => "Checking and saving the learned draft.",
                            }
                        } else if matches!(intent.action, crate::view_tune_connection::Action::Connect) {
                            "Could not connect verified preview. Check the bridge in Devices."
                        } else { "Tune changed or needs fresh verified reports. Try again." };
                    }
                    None
                }
                settings_wire::Edit::TuneDraft(_) => {
                    if let Some(reply) = self.snapshot.tune_reply.filter(|reply|
                        reply.request == pending.id && reply.epoch == pending.focus_epoch) {
                        self.pending_settings = None;
                        self.settings_feedback = if reply.accepted { "Draft updated in this window only." }
                            else { "Check the draft values and try again." };
                    }
                    None
                }
                settings_wire::Edit::Startup(_) => {
                    if let Some((id, epoch, result)) = self.snapshot.startup.and_then(|p| p.reply) {
                        if id == pending.id && epoch == pending.focus_epoch {
                            self.pending_settings = None;
                            self.settings_feedback = result.text();
                        }
                    }
                    None
                }
                settings_wire::Edit::SetupCheck(_) => {
                    if let Some(reply) = self.snapshot.setup_reply.filter(|reply|
                        reply.request == pending.id && reply.epoch == pending.focus_epoch) {
                        self.pending_settings = None;
                        self.settings_feedback = if reply.accepted { "" } else { "The bridge check could not start. Choose the device again." };
                    }
                    None
                }
                settings_wire::Edit::SetupDraft(_) => {
                    if let Some(reply) = self.snapshot.setup_reply.filter(|reply|
                        reply.request == pending.id && reply.epoch == pending.focus_epoch) {
                        self.pending_settings = None;
                        self.settings_feedback = if reply.accepted { "Selection updated in this view only." }
                            else { "The available devices changed. Choose again." };
                    }
                    None
                }
                settings_wire::Edit::SwitchInput(_) | settings_wire::Edit::ScanInput(_) | settings_wire::Edit::AssignInput(_) | settings_wire::Edit::RemoveInput(_)
                | settings_wire::Edit::DiscoverInputMonitors | settings_wire::Edit::ScanDiscoveredMonitor(_) => {
                    if let Some(reply) = self.snapshot.input_reply.filter(|reply|
                        reply.request == pending.id && reply.epoch == pending.focus_epoch) {
                        self.pending_settings = None;
                        self.settings_feedback = reply.feedback();
                    }
                    None
                }
                settings_wire::Edit::DisplayGroup(_) => self.snapshot.display_groups,
                settings_wire::Edit::CheckDisplayStatus => {
                    if let Some(reply) = self.snapshot.display_read.filter(|reply| reply.request == pending.id && reply.epoch == pending.focus_epoch) {
                        self.pending_settings = None;
                        self.settings_feedback = if reply.reading.is_some_and(|reading| reading.outputs.is_some() || reading.saver.is_some()) {
                            "Display status updated."
                        } else { "Display status couldnâ€™t be checked. Try again." };
                    }
                    None
                }
                settings_wire::Edit::OledScreensDiscover => {
                    if let Some(reply) = self.snapshot.oled_rules.as_ref().and_then(|rules| rules.screen_check)
                        .filter(|reply| reply.request == pending.id && reply.epoch == pending.focus_epoch) {
                        self.pending_settings = None;
                        self.settings_feedback = if reply.success { "" } else { "Couldn't list eligible displays. Try again." };
                    }
                    None
                }
                settings_wire::Edit::OledChooseOverrides(_) => {
                    if let Some(reply) = self.snapshot.oled_rules.as_ref().and_then(|rules| rules.override_check)
                        .filter(|reply| reply.request == pending.id && reply.epoch == pending.focus_epoch) {
                        self.pending_settings = None;
                        self.settings_feedback = if reply.success { "" } else { "The app rule changed. Select it again." };
                    }
                    None
                }
                settings_wire::Edit::OledScreenAdd(_) | settings_wire::Edit::OledPlaybackOnly(_) | settings_wire::Edit::OledOff | settings_wire::Edit::OledSoftwareEnable | settings_wire::Edit::OledBrightnessEnable | settings_wire::Edit::OledScreen(_) | settings_wire::Edit::OledScreenRemove(_) | settings_wire::Edit::OledRule(_) | settings_wire::Edit::OledScreenOverride(_) | settings_wire::Edit::OledAdd(_)
                    | settings_wire::Edit::OledRemove(_) => self.snapshot.oled_scope,
                settings_wire::Edit::OledCaptureApp if self.snapshot.oled_capture_pending => {
                    self.pending_settings = None;
                    self.settings_feedback = "Switch to the app, then return to PresSense within 15 seconds.";
                    None
                }
                settings_wire::Edit::OledCaptureApp | settings_wire::Edit::OledDiscoverApps => {
                    if let Some(reply) = self.snapshot.oled_app_status.filter(|reply|
                        reply.request == pending.id && reply.epoch == pending.focus_epoch) {
                        self.pending_settings = None;
                        self.settings_feedback = if reply.success { "" } else { "Couldn't list running apps. Try again." };
                    }
                    None
                }
                settings_wire::Edit::UpdateInformation(_, _) => None,
                settings_wire::Edit::KeepInTrayOnClose(_) | settings_wire::Edit::Shortcut(_) | settings_wire::Edit::Notifications(_) | settings_wire::Edit::NotificationTheme(_) | settings_wire::Edit::OverviewDebug(_) | settings_wire::Edit::StartMonitoringAtLogin(_) | settings_wire::Edit::Preview(_) => self.snapshot.notifications.map(|view| view.scope),
            };
            if let Some(scope) = scope {
                if let Some(reply) = scope.reply.filter(|reply| reply.request == pending.id && reply.epoch == pending.focus_epoch) {
                    self.pending_settings = None;
                    self.settings_feedback = match reply.persisted {
                        Some(result) if result.monitor == settings_wire::MonitorUpdate::OledEnabledWorker && result.revision == scope.revision =>
                            "OLED protection enabled. It follows the saved idle settings for each selected screen.",
                        Some(result) if result.monitor == settings_wire::MonitorUpdate::OledSavedNotActive && result.revision == scope.revision =>
                            "Saved, but OLED protection could not start. Check OLED status before trying again.",
                        Some(result) if result.revision != scope.revision => "Saved, but settings changed again. Showing the latest value.",
                        Some(result) if result.monitor == settings_wire::MonitorUpdate::Restarting => "Saved. Restarting monitoring.",
                        Some(result) if result.monitor == settings_wire::MonitorUpdate::ReloadRequested => "Saved. Monitoring reload requested.",
                        Some(result) if result.monitor == settings_wire::MonitorUpdate::ShortcutNotActive => "Saved, but the shortcut isnâ€™t active. Quit and relaunch PresSense.",
                        Some(result) if result.monitor == settings_wire::MonitorUpdate::ReloadFailed => "Saved, but the change couldnâ€™t be applied. Restart monitoring.",
                        Some(result) if matches!(result.monitor, settings_wire::MonitorUpdate::OledRestoreFailed | settings_wire::MonitorUpdate::OledRestorePending) => "Off saved. See brightness restoration status.",
                        Some(_) if pending.edit == settings_wire::Edit::OledOff => "Off saved.",
                        Some(_) => "Saved.",
                        None if matches!(pending.edit, settings_wire::Edit::SaveSystemSaver(_)) =>
                            "System Screensaver wasn't saved. Check that every active display is included, or check display groups in standard Settings.",
                        None => reply.shortcut_issue.map_or("Not saved. Check PresSense and try again.", settings_wire::ShortcutIssue::text),
                    };
                    self.timing_draft = None;
                    self.notifications_draft = None;
                }
            }
        }
        if let (Some(pending), Some(reply)) = (self.pending_preview, self.snapshot.notifications.and_then(|view| view.preview_reply)) {
            if reply.request == pending.id && reply.epoch == pending.focus_epoch {
                self.pending_preview = None;
                self.preview_feedback = match reply.preview {
                    Some(true) => "Preview started.", Some(false) => "Preview canceled.", None => "Preview unavailable. Try again.",
                };
            }
        }
        let mut tune_visible = false;
        let mut startup_visible = false;
        let mut wake_visible = false;
        let size = ctx.available_rect().size();
        let wide_nav = size.x >= 850. && size.y >= 490.;
        if wide_nav {
            egui::SidePanel::left("overview-navigation").exact_width(156.).resizable(false)
                .show(ctx, |ui| self.overview_navigation(ui, focused && !closing, false));
        }
        use crate::app::quick_access::Destination as D;
        egui::CentralPanel::default().show(ctx, |ui| {
            if focused && !closing && self.close_pending.is_none() {
                let snapshot = &self.snapshot;
                if let Some(target) = self.settings_find.show(ui, |target| match target {
                    D::About => true,
                    D::Monitoring | D::Camera | D::Display | D::Media | D::Power =>
                        snapshot.settings.is_some() && snapshot.absence.is_some(),
                    D::Developer => snapshot.settings.is_some(),
                    D::Background => snapshot.background.is_some(),
                    D::Notifications => snapshot.notifications.is_some(),
                    D::Shortcuts => snapshot.shortcuts.is_some(),
                    D::Oled => snapshot.hardware.is_some(),
                    D::Hdr => snapshot.hardware.is_some() && snapshot.quick_hints.as_ref().is_some_and(|h| h.hdr.is_some()),
                    D::Inputs => snapshot.hardware.is_some() && snapshot.monitor_inputs.is_some(),
                    D::Overview => false,
                }) { self.quick_navigate(target); }
            }
            egui::ScrollArea::vertical().show(ui, |ui| {
            if !self.close_feedback.is_empty() { ui.label(self.close_feedback); }
            if self.close_pending.is_some() { return; }
            self.quick_anchor(ui, crate::app::quick_access::Destination::Overview);
            ui.heading("Presence overview");
            crate::app::quick_access::presence_frame(ui).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let width = ui.available_rect_before_wrap().right();
                let eyebrow = ui.label("Presence state").rect;
                if focused {
                    let text = ui.heading(&self.snapshot.title).rect
                        .union(ui.label(&self.snapshot.reason).rect)
                        .union(ui.label(&self.snapshot.next).rect);
                    if self.section == Section::All {
                        let area = crate::app::range_blip::free_gutter(width, text);
                        let (depth, wake) = crate::app::range_blip::display(self.snapshot.range_depth.filter(|_| area.is_some()),
                            crate::app::range_blip::monotonic_ms(), ctx.input(|input| input.predicted_dt));
                        if let Some((depth, area)) = depth.zip(area) {
                            crate::app::range_blip::paint(ui, area, Some(depth));
                        }
                        if let Some(delay) = wake { ctx.request_repaint_after(delay); }
                    }
                } else {
                    ui.weak("Live detail paused while Settings is unfocused.");
                }
                if self.section == Section::All {
                    let header = egui::Rect::from_min_max(eyebrow.min, egui::pos2(width, eyebrow.bottom()));
                    self.overview_controls(ui, header, focused && !closing);
                    self.monitoring_button(ui, focused && !closing,
                        crate::app::quick_access::MonitorPlacement::Overview);
                }
            });
            if !wide_nav { self.overview_navigation(ui, focused && !closing, true); }
            if !focused { return; }
            if self.section == Section::All {
                if let Some(debug) = self.snapshot.overview_debug.as_ref() { debug.show(ui); }
            }
            if let Some(before) = self.snapshot.theme {
                let theme = crate::app::view_appearance_picker(ui, ctx, before.theme, self.pending_theme.is_some() || !self.snapshot.theme_writable);
                if theme != before.theme {
                    let Some(id) = self.request_id.checked_add(1) else { return; };
                    let request = theme_wire::Request { generation: self.generation, focus_epoch: self.focus_epoch,
                        id, expected_revision: before.revision, theme };
                    if self.outgoing.request(ChildPacket::Theme(request)) {
                        self.request_id = id;
                        self.pending_theme = Some((request, before));
                        self.feedback = "Saving theme.";
                    }
                }
                if !self.feedback.is_empty() { ui.label(self.feedback); }
                if !self.snapshot.theme_writable { ui.weak("Reopen Settings to change the theme."); }
            }
            if self.section.shows(Section::General) {
                let jump = self.quick_jump;
                self.quick_anchor(ui, D::About);
                if self.about.header(ui, jump, None) {
                    if let Some(projected) = self.snapshot.updates.as_ref() {
                        if let Some(edit) = projected.render(ui, focused && self.pending_settings.is_none()) {
                            let seq = projected.sequence;
                            if let Some(id) = self.request_id.checked_add(1) {
                                let request = settings_wire::Request { generation: self.generation,
                                    focus_epoch: self.focus_epoch, id, expected_revision: [0;32],
                                    edit: settings_wire::Edit::UpdateInformation(seq, edit) };
                                if self.outgoing.request(ChildPacket::Settings(request)) { self.request_id = id; }
                            }
                        }
                    }
                    ui.separator();
                    crate::contributors::render(ui);
                }
                crate::app_update_view::documentation(ui);
            }
            if let Some(settings) = self.snapshot.settings.filter(|_| self.section.shows(Section::General)) {
                egui::CollapsingHeader::new("General settings").open(self.section.expand()).show(ui, |ui| {
                    use crate::app::settings_view::{presence_timing, ProfileEdit};
                    if let Some(scope) = self.snapshot.absence {
                        let enabled = scope.writable && self.pending_settings.is_none();
                        let draft = self.timing_draft.filter(|draft| draft.0 == scope.revision)
                            .map_or(settings.timing, |draft| draft.1);
                        self.quick_anchor(ui, crate::app::quick_access::Destination::Monitoring);
                        let edits = ui.add_enabled_ui(enabled, |ui| presence_timing(ui, draft)).inner;
                        let draft = draft.with_patch(edits);
                        let patch = draft.diff(settings.timing);
                        if enabled && patch != Default::default() && patch.valid_for(settings.timing)
                            && !ui.input(|input| input.pointer.any_down())
                        {
                            self.request_settings(scope.revision, settings_wire::Edit::Profile(ProfileEdit::Timing(patch)));
                        }
                        self.timing_draft = (draft != settings.timing).then_some((scope.revision, draft));
                        let enabled = scope.writable && self.pending_settings.is_none();
                        let mut policy = settings.display_policy;
                        self.quick_anchor(ui, D::Display);
                        ui.heading(D::Display.title());
                        crate::app::settings_view::display_policy_choices(ui, &mut policy, "Sleep & wake", false, enabled, true);
                        let wake_pane = self.wake_page.filter(|page| page.active && page.focus == self.focus_epoch)
                            .map(|page| page.sequence);
                        use crate::view_wake_route::SavedStatus;
                        let status = match settings.wake_route {
                            SavedStatus::OtherPolicy =>
                                "Select the saved Sleep & wake policy separately from any USB continuity confirmation.",
                            SavedStatus::NeedsCheckedBridge =>
                                "No checked saved bridge matches this session. Check and use the bridge in Devices first.",
                            SavedStatus::NoSavedConfirmation if matches!(settings.wake_prepare,
                                crate::view_wake_route::PrepareStatus::Unavailable) =>
                                "USB continuity is not confirmed for this bridge. Stop monitoring and finish other setup work before checking.",
                            SavedStatus::NoSavedConfirmation =>
                                "After personally checking that USB stays connected during sleep, use the separate confirmation here.",
                            SavedStatus::SavedForCheckedBridge =>
                                "USB continuity is saved for the checked bridge. This does not test power or display behavior.",
                        };
                        let route_status = ui.weak(status);
                        wake_visible = settings.wake_route != SavedStatus::OtherPolicy && ui.is_rect_visible(route_status.rect);
                        use crate::view_wake_route::sleep_policy::{Status as Sleep, Prepare as SleepPrepare, Confirm as SleepConfirm};
                        let sleep_ready = self.pending_settings.is_none() && self.close_pending.is_none();
                        let pane_open = wake_pane.is_some();
                        let action = match settings.sleep_policy {
                            Sleep::Unavailable if settings.display_policy == Some(crate::app::settings_view::DisplayPolicy::SystemIdle) => {
                                // The button's actual clipped rectangle establishes
                                // pane visibility, even on the quiet initial frame.
                                let button = ui.add_enabled(false, egui::Button::new("Review Sleep & wake policy"));
                                wake_visible |= ui.is_rect_visible(button.rect);
                                ui.weak("Stop monitoring and select the active displays. Other existing policies or prior verification may need standard Settings.");
                                None
                            }
                            Sleep::Unavailable => None,
                            Sleep::Available | Sleep::Rejected => {
                                if settings.sleep_policy == Sleep::Rejected {
                                    ui.weak("Sleep & wake was not saved. Check the active display selection and retry.");
                                }
                                let button = ui.add_enabled(sleep_ready && pane_open, egui::Button::new("Review Sleep & wake policy"));
                                wake_visible |= ui.is_rect_visible(button.rect);
                                if button.clicked() { wake_pane.map(|pane| settings_wire::Edit::PrepareSleep(SleepPrepare { pane })) } else { None }
                            }
                            Sleep::Confirm(ticket) => {
                                ui.weak("Save the policy for the selected displays? This does not confirm USB continuity, start monitoring, or change display power.");
                                let button = ui.add_enabled(sleep_ready && pane_open, egui::Button::new("Confirm Sleep & wake policy"));
                                wake_visible |= ui.is_rect_visible(button.rect);
                                if button.clicked() { wake_pane.map(|pane| settings_wire::Edit::ConfirmSleep(SleepConfirm { pane, ticket })) } else { None }
                            }
                            Sleep::Saving => {
                                let saving = ui.weak("Checking displays and saving only the policy.");
                                wake_visible |= ui.is_rect_visible(saving.rect);
                                None
                            }
                            Sleep::Saved => { ui.weak("Sleep & wake policy saved. Monitoring did not start; USB continuity was not confirmed."); None }
                            Sleep::Unconfirmed => { ui.weak("Sleep & wake save could not be confirmed. Quit and reopen PresSense."); None }
                        };
                        if let Some(action) = action {
                            self.request_settings(scope.revision, action);
                            self.pending_settings = None;
                            self.settings_feedback = "";
                        }
                        use crate::view_wake_route::PrepareStatus;
                        match settings.wake_prepare {
                            PrepareStatus::Unavailable => {}
                            PrepareStatus::Ready => {
                                let check_route = ui.add_enabled(enabled && wake_pane.is_some(),
                                    egui::Button::new("Check saved USB and display route"));
                                wake_visible = wake_check_visible(ui, route_status.rect, check_route.rect);
                                if check_route.clicked() {
                                    if let Some(pane) = wake_pane {
                                        self.request_settings([0; 32], settings_wire::Edit::CheckWakeRoute { pane });
                                    }
                                    self.pending_settings = None;
                                    self.settings_feedback = "";
                                }
                            }
                            PrepareStatus::Checking => { ui.weak("Checking the saved route without opening the bridge or changing power."); }
                            PrepareStatus::Confirm(ticket) => {
                                ui.weak("The checked USB and display route matched. This did not test sleep or USB continuity.");
                                let id = egui::Id::new(("personal-usb-continuity", self.focus_epoch, wake_pane, ticket));
                                let mut personally_checked = ui.data(|data| data.get_temp::<bool>(id).unwrap_or(false));
                                let check = ui.checkbox(&mut personally_checked, "I personally checked that this USB port stays connected while the display sleeps");
                                wake_visible |= ui.is_rect_visible(check.rect);
                                if check.changed() {
                                    ui.data_mut(|data| data.insert_temp(id, personally_checked));
                                }
                                let save = ui.add_enabled(enabled && wake_pane.is_some() && personally_checked,
                                    egui::Button::new("Save USB continuity"));
                                wake_visible |= ui.is_rect_visible(save.rect);
                                if save.clicked() {
                                    ui.data_mut(|data| data.remove::<bool>(id));
                                    if let Some(pane) = wake_pane {
                                        self.request_settings([0; 32], settings_wire::Edit::ConfirmWakeContinuity { pane, ticket, personal_check: true });
                                    }
                                    self.pending_settings = None;
                                    self.settings_feedback = "";
                                }
                            }
                            PrepareStatus::Saving => { ui.weak("Rechecking the saved route and saving only USB continuity."); }
                            PrepareStatus::Unconfirmed => { ui.weak("USB continuity save could not be confirmed. Quit and reopen PresSense."); }
                            PrepareStatus::NotVerified => { ui.weak("The saved route could not be verified. Check the bridge and display selection, then refocus to retry."); }
                        }
                        if let Some(shade) = self.snapshot.shade { shade.render(ui, &mut self.shade_open); }
                        else { self.shade_open = false; }
                        if enabled && policy != settings.display_policy {
                            if let Some(next) = policy {
                                self.request_settings(scope.revision, settings_wire::Edit::Profile(ProfileEdit::DisplayPolicy(next)));
                            }
                        }
                        self.quick_anchor(ui, crate::app::quick_access::Destination::Media);
                        let media_enabled = scope.writable && self.pending_settings.is_none();
                        let media = ui.add_enabled_ui(media_enabled, |ui|
                            crate::app::settings_view::away_media(ui, settings.media, D::Media.title())).inner;
                        if media_enabled && media != Default::default() && media.valid_for(settings.media) {
                            self.request_settings(scope.revision, settings_wire::Edit::Profile(ProfileEdit::Media(media)));
                        }
                        self.quick_anchor(ui, D::Power);
                        ui.heading("System and display");
                        let enabled = scope.writable && self.pending_settings.is_none();
                        let power = ui.add_enabled_ui(enabled, |ui| crate::app::settings_view::power_policy(
                            ui, settings.power, ["Keep display awake while present".into(),
                                "Keep system awake while present".into(), "Lock after confirmed absence".into()], true, true,
                        )).inner;
                        if enabled && power != Default::default() && power.valid() {
                            self.request_settings(scope.revision, settings_wire::Edit::Profile(ProfileEdit::Power(power)));
                        }
                    }
                });
            }
            if let Some(setup) = self.snapshot.setup.filter(|_| self.section.shows(Section::Devices)) {
                egui::CollapsingHeader::new("Devices").open(self.section.expand()).show(ui, |ui| {
                    if let Some(choice) = setup.render(ui, self.snapshot.setup_draft_ready && self.pending_settings.is_none()) {
                        self.request_settings([0; 32], settings_wire::Edit::SetupDraft(choice));
                    }
                    if let Some(check) = setup.render_check(ui, self.snapshot.setup_draft_ready && self.pending_settings.is_none()) {
                        self.request_settings([0; 32], settings_wire::Edit::SetupCheck(check));
                    }
                    if self.section == Section::Devices {
                        self.monitoring_button(ui, focused && !closing,
                            crate::app::quick_access::MonitorPlacement::Devices);
                    }
                });
            }
            if let Some((settings, scope)) = self.snapshot.settings.zip(self.snapshot.absence)
                .filter(|_| self.section.shows(Section::Camera))
            {
                use crate::app::settings_view::ProfileEdit;
                egui::CollapsingHeader::new(D::Camera.title()).open(self.section.expand()).show(ui, |ui| {
                    self.quick_anchor(ui, crate::app::quick_access::Destination::Camera);
                    let enabled = scope.writable && self.pending_settings.is_none();
                    let camera = ui.add_enabled_ui(enabled, |ui| crate::app::camera_settings_view::render_policy(
                        ui, settings.camera, ["Use camera for presence checks".into(),
                            "Check when I step away".into(), "Check when I return".into()], false,
                    )).inner;
                    if enabled && camera != Default::default() && camera.valid_for(settings.camera) {
                        self.request_settings(scope.revision, settings_wire::Edit::Profile(ProfileEdit::Camera(camera)));
                    }
                    let pick = self.snapshot.camera_selection_ready && self.pending_settings.is_none();
                    if ui.add_enabled(pick, egui::Button::new("Find cameras")).clicked() {
                        self.request_settings(scope.revision, settings_wire::Edit::DiscoverCameras);
                    }
                    let verify = self.snapshot.camera_listing.as_ref().and_then(|list| list.verifies_selected());
                    if let Some(listing) = &self.snapshot.camera_listing {
                        if let Some(choice) = listing.render(ui, pick && self.pending_settings.is_none()) {
                            self.request_settings(scope.revision, settings_wire::Edit::SelectCamera(choice));
                        }
                    }
                    if let Some(verify) = verify {
                        if ui.add_enabled(pick && self.pending_settings.is_none(), egui::Button::new("Test camera")).clicked() {
                            self.request_settings(scope.revision, settings_wire::Edit::VerifyCamera(verify));
                        }
                        ui.weak("A test opens the selected camera briefly and shows only the result, not video.");
                        if let Some(reply) = self.camera_test_result.filter(|reply|
                            reply.epoch == self.focus_epoch && reply.revision == scope.revision && reply.listing == verify.listing) {
                            ui.label(reply.result.message());
                        }
                    }
                    ui.weak("Stop monitoring and turn off camera checks to select or test a camera. After changing your selection, find cameras again to test it. Manage access in Windows camera privacy settings.");
                });
            }
            if let Some(notification) = self.snapshot.notifications.filter(|_| self.section.shows(Section::Notifications)) {
                self.quick_anchor(ui, D::Notifications);
                egui::CollapsingHeader::new(D::Notifications.title()).open(self.section.expand()).show(ui, |ui| {
                    let mut draft = self.notifications_draft.filter(|draft| draft.0 == notification.scope.revision)
                        .map_or(notification.rules, |draft| draft.1);
                    let enabled = notification.scope.writable && self.pending_settings.is_none();
                    notification.edit(ui, &mut draft, enabled);
                    if enabled && draft != notification.rules && draft.valid_for_view()
                        && !ui.input(|input| input.pointer.any_down())
                    {
                        self.request_settings(notification.scope.revision, settings_wire::Edit::Notifications(draft));
                    }
                    self.notifications_draft = (draft != notification.rules).then_some((notification.scope.revision, draft));
                    if let Some(settings) = self.snapshot.settings {
                        let enabled = notification.scope.writable && self.pending_settings.is_none();
                        let next = ui.add_enabled_ui(enabled, |ui| crate::app::settings_view::notification_theme_choice(
                            ui, settings.notification_matches_theme)).inner;
                        if let Some(next) = next.filter(|_| enabled) {
                            self.request_settings(notification.scope.revision, settings_wire::Edit::NotificationTheme(next));
                        }
                    }
                    let caption = if notification.preview_running { "Cancel preview" } else { "Preview notification" };
                    let can_preview = self.pending_preview.is_none() && (notification.preview_running ||
                        notification.preview_ready && self.pending_settings.is_none());
                    if ui.add_enabled(can_preview, egui::Button::new(caption)).clicked() {
                        let action = if notification.preview_running { settings_wire::PreviewAction::Cancel } else { settings_wire::PreviewAction::Start };
                        self.request_settings(notification.scope.revision, settings_wire::Edit::Preview(action));
                    }
                    if !self.preview_feedback.is_empty() { ui.label(self.preview_feedback); }
                });
            }
            if self.section.shows(Section::Developer) {
                if let Some(settings) = self.snapshot.settings {
                    self.quick_anchor(ui, D::Developer);
                    egui::CollapsingHeader::new(D::Developer.title()).open(self.section.expand()).show(ui, |ui| {
                        let scope = self.snapshot.notifications.map(|notification| notification.scope);
                        let ready = settings.overview_debug_editable && self.pending_settings.is_none() && scope.is_some_and(|scope| scope.writable);
                        if let Some(next) = crate::app::settings_view::overview_debug_choice(ui, settings.show_overview_debug, ready) {
                            if let Some(scope) = scope.filter(|_| ready) {
                                self.request_settings(scope.revision, settings_wire::Edit::OverviewDebug(next));
                            }
                        }
                        #[cfg(feature = "developer-webhooks-transport")]
                        self.render_developer_events(ui);
                    });
                }
            }
            if let Some(background) = self.snapshot.background.filter(|_| self.section.shows(Section::Background)) {
                self.quick_anchor(ui, D::Background);
                egui::CollapsingHeader::new("Background").open(self.section.expand()).show(ui, |ui| {
                    startup_visible = true;
                    let scope = self.snapshot.notifications.map(|notification| notification.scope);
                    let ready = self.pending_settings.is_none() && scope.is_some_and(|scope| scope.writable);
                    let edit = ui.add_enabled_ui(ready, |ui|
                        crate::app::background_settings_view::render_scoped(ui, background, self.snapshot.tray_close_editable)).inner;
                    if let Some(scope) = scope.filter(|_| ready) {
                        if let Some(keep) = edit.tray.filter(|_| self.snapshot.tray_close_editable) {
                            self.request_settings(scope.revision, settings_wire::Edit::KeepInTrayOnClose(keep));
                        } else if let Some(start) = edit.start_monitoring {
                            self.request_settings(scope.revision, settings_wire::Edit::StartMonitoringAtLogin(start));
                        }
                    }
                    if let Some(startup) = self.snapshot.startup {
                        use crate::app::startup_registration::{Edit, Status};
                        ui.label(startup.status.text());
                        let ready = startup.writable && self.pending_settings.is_none();
                        let mut command = None;
                        if let Some((id, enable)) = startup.offer {
                            ui.label(if enable { "Register this PresSense to launch at sign-in?" }
                                else { "Remove this PresSense registration at sign-in?" });
                            if ui.add_enabled(ready, egui::Button::new("Confirm startup change")).clicked() {
                                command = Some(Edit::Confirm(id));
                            } else if ui.add_enabled(ready, egui::Button::new("Cancel startup change")).clicked() {
                                command = Some(Edit::Cancel);
                            }
                        } else {
                            if ui.add_enabled(ready, egui::Button::new("Check Windows startup registration")).clicked() {
                                command = Some(Edit::Check);
                            }
                            let enabled = startup.status == Status::Registered;
                            if matches!(startup.status, Status::Registered | Status::Disabled) &&
                                ui.add_enabled(ready, egui::Button::new(if enabled { "Disable launch at sign-in" }
                                    else { "Enable launch at sign-in" })).clicked()
                            {
                                command = Some(Edit::Prepare(!enabled));
                            }
                        }
                        if let Some(command) = command {
                            self.request_settings(startup.revision, settings_wire::Edit::Startup(command));
                        }
                    }
                });
            }
            if let Some(tune) = self.snapshot.tune.filter(|_| self.section.shows(Section::Tune)) {
                egui::CollapsingHeader::new("Tune").open(self.section.expand()).show(ui, |ui| {
                    tune_visible = true;
                    use crate::app::tune_panel_view::{self, Intent};
                    tune.render(ui);
                    if let Some(connection) = self.snapshot.tune_connection {
                        use crate::view_tune_connection::{Action, Intent as TuneIntent, Phase};
                        match connection.phase {
                            Phase::NeedsVerifiedSetup => { ui.weak("Check the selected bridge in Devices before connecting verified preview."); }
                            Phase::Unavailable => { ui.weak("Stop monitoring and finish device checks before connecting."); }
                            Phase::Connecting => { ui.weak("Connecting verified previewâ€¦"); }
                            Phase::Retiring => { ui.weak("Disconnecting verified previewâ€¦"); }
                            Phase::Quarantined => { ui.weak("Could not confirm the preview closed. No other bridge connection can start yet."); }
                            Phase::Ready | Phase::Connected | Phase::WaitingForRadar => {
                                if connection.phase == Phase::WaitingForRadar { ui.weak("Waiting for a fresh radar reportâ€¦"); }
                                let (label, action) = if connection.phase != Phase::Ready {
                                    ("Disconnect preview", Action::Disconnect)
                                } else { ("Connect verified preview", Action::Connect) };
                                if ui.add_enabled(self.pending_settings.is_none() && connection.page.is_some(), egui::Button::new(label)).clicked() {
                                    if let Some(page) = connection.page {
                                        self.request_settings(connection.revision, settings_wire::Edit::TuneConnection(TuneIntent { action, page }));
                                    }
                                }
                            }
                        }
                        if let Some(state) = connection.removal {
                            use crate::view_tune_connection::Removal;
                            let mut action = None;
                            let removal_ready = self.pending_settings.is_none() && connection.page.is_some()
                                && self.snapshot.tune_draft.is_none_or(|draft| draft.local == draft.saved);
                            if !removal_ready && matches!(state, Removal::Available | Removal::Confirm(_))
                                && self.snapshot.tune_draft.is_some_and(|draft| draft.local != draft.saved) {
                                ui.weak("Reset the temporary Tune draft before removing saved learned fields.");
                            }
                            match state {
                                Removal::Available | Removal::Rejected => {
                                    if state == Removal::Rejected {
                                        ui.label("Saved learned fields were not removed. Recheck the saved settings before retrying.");
                                    }
                                    if ui.add_enabled(removal_ready,
                                        egui::Button::new("Review removal of saved learned fields")).clicked() {
                                        action = Some(Action::OfferRemoval);
                                    }
                                }
                                Removal::Confirm(ticket) => {
                                    ui.label("Remove the saved learned fields (including any incomplete fields)? Other settings are kept. This cannot be undone here.");
                                    if ui.add_enabled(removal_ready,
                                        egui::Button::new("Confirm removal of saved learned fields")).clicked() {
                                        action = Some(Action::ConfirmRemoval(ticket));
                                    }
                                }
                                Removal::Saving => { ui.label("Checking and removing the saved learned fields."); }
                                Removal::Removed => { ui.label("Saved learned fields removed. This did not start monitoring."); }
                                Removal::Unconfirmed => { ui.label("Removal was not confirmed. Quit and reopen PresSense before editing or starting monitoring."); }
                            }
                            if let Some((action, page)) = action.zip(connection.page) {
                                self.request_settings(connection.revision, settings_wire::Edit::TuneConnection(TuneIntent { action, page }));
                            }
                        }
                        if let Some(state) = connection.holdout {
                            use crate::view_tune_connection::HoldoutProjection;
                            let mut chosen = None;
                            match state {
                                HoldoutProjection::Connecting => { ui.label("Retiring preview and opening the verified bridge for holdout."); }
                                HoldoutProjection::Guided { stage, left_ms } => {
                                    const CUES: [&str; 6] = ["Sit normally", "Lean forward", "Walk away",
                                        "Stay away", "Approach the setup", "Return to your seat"];
                                    if let Some(cue) = CUES.get(stage as usize) { ui.label(*cue); }
                                    if left_ms > 0 { ui.weak(format!("Hold for {} more seconds", left_ms.div_ceil(1000))); }
                                    if ui.add_enabled(left_ms == 0 && self.pending_settings.is_none(),
                                        egui::Button::new(if stage == 5 { "Finish holdout" } else { "Next posture" })).clicked() {
                                        chosen = Some(Action::AdvanceHoldout(stage));
                                    }
                                }
                                HoldoutProjection::Passed => {
                                    ui.label("Independent holdout passed. Nothing has been saved.");
                                    if ui.add_enabled(self.pending_settings.is_none(), egui::Button::new("Review learned draft save")).clicked() {
                                        chosen = Some(Action::OfferApply);
                                    }
                                }
                                HoldoutProjection::Confirm { ticket } => {
                                    ui.label("Save this verified learned draft for the selected bridge and display? Monitoring stays off.");
                                    if ui.add_enabled(self.pending_settings.is_none(), egui::Button::new("Confirm and save learned draft")).clicked() {
                                        chosen = Some(Action::ConfirmApply(ticket));
                                    }
                                }
                                HoldoutProjection::Saving => { ui.label("Checking and saving the learned draft."); }
                                HoldoutProjection::DidNotPass => { ui.label("Independent holdout did not pass. Nothing has been saved."); }
                                HoldoutProjection::Unavailable => { ui.label("Independent holdout unavailable."); }
                            }
                            if matches!(state, HoldoutProjection::Connecting | HoldoutProjection::Guided { .. })
                                && ui.add_enabled(self.pending_settings.is_none(), egui::Button::new("Cancel holdout")).clicked() {
                                chosen = Some(Action::CancelHoldout);
                            }
                            if let Some((action, page)) = chosen.zip(connection.page) {
                                self.request_settings(connection.revision, settings_wire::Edit::TuneConnection(TuneIntent { action, page }));
                            }
                        }
                        if let Some(captures) = connection.captures {
                            use crate::tuning::tune_owner::Stage;
                            if captures.busy { ui.label("Capturing a posture. Keep this Tune panel open."); }
                            if captures.comparison {
                                ui.label("Verified comparison ready. Nothing saved yet.");
                                if !connection.holdout_wake_route_ready {
                                    ui.label("Before Holdout, confirm USB continuity for this checked bridge in standard Settings → Sleep & wake, then reconnect and collect fresh captures.");
                                }
                                if ui.add_enabled(captures.accepting && connection.holdout_wake_route_ready && self.pending_settings.is_none(),
                                    egui::Button::new("Start independent holdout")).clicked() {
                                    if let Some(page) = connection.page {
                                        self.request_settings(connection.revision, settings_wire::Edit::TuneConnection(
                                            TuneIntent { action: Action::StartHoldout, page }));
                                    }
                                }
                            }
                            ui.horizontal_wrapped(|ui| {
                                for (stage, name) in [(Stage::Sit, "Sit"), (Stage::Lean, "Lean"),
                                    (Stage::Away, "Away"), (Stage::Return, "Return")] {
                                    let label = if captures.complete[stage.index()] { format!("{name} âœ“") } else { name.into() };
                                    if ui.add_enabled(captures.accepting && self.pending_settings.is_none(),
                                        egui::Button::new(label)).clicked() {
                                        if let Some(page) = connection.page {
                                            self.request_settings(connection.revision, settings_wire::Edit::TuneConnection(
                                                TuneIntent { action: Action::Capture(stage), page }));
                                        }
                                    }
                                }
                            });
                            if ui.add_enabled(captures.accepting && captures.complete.into_iter().all(|done| done)
                                && self.pending_settings.is_none(), egui::Button::new("Fit verified comparison")).clicked() {
                                if let Some(page) = connection.page {
                                    self.request_settings(connection.revision, settings_wire::Edit::TuneConnection(
                                        TuneIntent { action: Action::Fit, page }));
                                }
                            }
                        }
                    }
                    if let Some((draft, revision)) = self.snapshot.tune_draft.zip(self.snapshot.tune_draft_revision) {
                        if let Some(edit) = draft.render_local(ui, self.pending_settings.is_none()) {
                            self.request_settings(revision, settings_wire::Edit::TuneDraft(edit));
                        }
                    }
                    for intent in tune_panel_view::navigation(ui).into_iter().flatten() {
                        match intent {
                            Intent::OpenCameraSettings => self.section = Section::Camera,
                            Intent::OpenEffects => self.section = Section::Effects,
                            Intent::AdjustFit { .. } => (),
                        }
                    }
                });
            }
            if let Some((preset, enabled)) = self.snapshot.effect.filter(|_| self.section.shows(Section::Effects)) {
                egui::CollapsingHeader::new("Effects").open(self.section.expand()).show(ui, |ui| {
                    let caption = crate::effects::OPTIONS.get(usize::from(preset)).map_or("Unknown", |(_, title)| title);
                    ui.label(format!("Saved effect: {caption}"));
                    ui.weak("The preview uses your saved effect without changing a display.");
                    let scope = self.snapshot.absence;
                    if let Some((saved, scope)) = self.snapshot.effect_draft.zip(scope) {
                        let draft = self.effect_draft.filter(|(revision, _)| *revision == scope.revision)
                            .map_or(saved, |(_, draft)| draft);
                        if self.pending_settings.is_none() && self.effect_pending.is_none() {
                            let draft = draft.edit(ui);
                            if draft != saved && draft.valid() && !ui.input(|input| input.pointer.primary_down()) {
                                self.effect_draft = None;
                                self.request_settings(scope.revision, settings_wire::Edit::EffectDraft(draft));
                            } else {
                                self.effect_draft = Some((scope.revision, draft));
                            }
                        }
                    } else {
                        self.effect_draft = None;
                        ui.weak("To edit effects, stop monitoring and use system idle, or open standard Settings.");
                    }
                    let ready = enabled && self.effect_pending.is_none() && self.pending_settings.is_none();
                    if ui.add_enabled(ready && scope.is_some(), egui::Button::new("Preview saved effect")).clicked() {
                        if let Some(scope) = scope { self.request_settings(scope.revision, settings_wire::Edit::EffectPreview); }
                    }
                    if !self.effects_feedback.is_empty() { ui.label(self.effects_feedback); }
                    if let Some((revision, started, strip)) = &self.effect_playing {
                        if scope.is_some_and(|scope| scope.revision == *revision) {
                            crate::app::effects_view::render_scoped_strip(ui, strip, started.elapsed());
                        } else {
                            self.effect_playing = None;
                        }
                    }
                });
            }
            if let Some(shortcuts) = self.snapshot.shortcuts.filter(|_| self.section.shows(Section::Shortcuts)) {
                self.quick_anchor(ui, D::Shortcuts);
                egui::CollapsingHeader::new(D::Shortcuts.title()).open(self.section.expand()).show(ui, |ui| {
                    let scope = self.snapshot.notifications.map(|view| view.scope);
                    let ready = self.snapshot.shortcuts_editable && self.pending_settings.is_none() && scope.is_some();
                    if let (Some(edit), Some(scope)) = (shortcuts.render(ui, &mut self.recorder, ready), scope) {
                        self.request_settings(scope.revision, settings_wire::Edit::Shortcut(edit));
                    }
                });
            }
            if let Some(hardware) = self.snapshot.hardware.filter(|_| self.section.shows(Section::Monitors)) {
                egui::CollapsingHeader::new("Monitors and protection").open(self.section.expand()).show(ui, |ui| {
                    if let Some(mut display) = self.snapshot.display {
                        if let Some(reading) = self.snapshot.display_read.and_then(|reply| reply.reading) {
                            display.configured_outputs_checked = reading.outputs.is_some();
                            display.known_outputs = reading.outputs.unwrap_or(0);
                            display.saver_checked = reading.saver.map(crate::app::settings_view::SaverReading::configured);
                        }
                        display.render(ui);
                        if let Some(saver) = self.snapshot.display_read.and_then(|reply| reply.reading).and_then(|reading| reading.saver) {
                            ui.weak(saver.guidance());
                            if let Some((check, scope)) = self.snapshot.saver_offer.zip(self.snapshot.absence) {
                                if ui.add_enabled(self.pending_settings.is_none(), egui::Button::new("Use System Screensaver")).clicked() {
                                    self.request_settings(scope.revision, settings_wire::Edit::SaveSystemSaver(check));
                                }
                                ui.weak("This saves the choice without starting a screensaver. All active displays must be included.");
                            }

                        }
                        if ui.add_enabled(self.snapshot.display_check_available && self.pending_settings.is_none(),
                            egui::Button::new("Check display status")).clicked() {
                            self.request_settings([0; 32], settings_wire::Edit::CheckDisplayStatus);
                        }
                    }
                    if let Some(groups) = self.snapshot.display_groups {
                        use crate::display_group_owner::Edit;
                        let ready = groups.writable && self.pending_settings.is_none();
                        ui.horizontal_wrapped(|ui| {
                            if ui.add_enabled(ready, egui::Button::new("Use all detected displays")).clicked() {
                                self.request_settings(groups.revision, settings_wire::Edit::DisplayGroup(Edit::UseAllDetected));
                            }
                            if self.snapshot.display_group_configured
                                && ui.add_enabled(ready && self.snapshot.display_group_clear_allowed, egui::Button::new("Clear group")).clicked() {
                                self.request_settings(groups.revision, settings_wire::Edit::DisplayGroup(Edit::ClearGroup));
                            }
                        });
                        if self.snapshot.display_group_configured && !self.snapshot.display_group_clear_allowed {
                            ui.weak("System Screensaver needs every active display. Choose OS idle before clearing the group.");
                        }
                        ui.weak("Use at least two active displays with monitoring stopped. Import advanced groups in standard Settings.");
                    }
                    hardware.render(ui);
                    let mut input_hdr = None;
                    self.quick_anchor(ui, crate::app::quick_access::Destination::Hdr);
                    if let Some((hints, hdr)) = self.snapshot.quick_hints.as_ref().and_then(|hints| Some((hints, hints.hdr.as_ref()?))) {
                        ui.strong("HDR format");
                        ui.weak("Open the full PresSense window to choose a quick control display or edit app rules.");
                        let ready = self.pending_settings.is_none() && hints.lifecycle.is_some_and(|life| life.hdr.is_some());
                        if ui.add_enabled(ready && hdr.ready, egui::Button::new("Toggle Dolby Vision"))
                            .on_hover_text(if hdr.ready { hints.hdr_chord.as_deref().unwrap_or(hdr.label.as_str()) } else { hdr.reason.as_str() })
                            .clicked() {
                            if let Some(life) = hints.lifecycle {
                                input_hdr = Some((life.revision, crate::app::quick_access::Intent::Hdr { generation: hdr.generation, follow: false }));
                            }
                        }
                        if ready && hdr.follow && ui.button("Follow automation").clicked() {
                            if let Some(life) = hints.lifecycle {
                                input_hdr = Some((life.revision, crate::app::quick_access::Intent::Hdr { generation: hdr.generation, follow: true }));
                            }
                        }
                    }
                    if let Some((revision, intent)) = input_hdr {
                        self.request_settings(revision, settings_wire::Edit::QuickAccess(intent));
                    }
                    self.quick_anchor(ui, crate::app::quick_access::Destination::Inputs);
                    let mut input = None;
                    if let Some(saved) = &self.snapshot.monitor_inputs {
                        if let Some(outcome) = saved.recovery {
                            ui.label(crate::view_input::Reply { request: 0, epoch: 0, outcome }.feedback());
                        }
                        let ready = saved.ready && self.pending_settings.is_none();
                        for row in &saved.rows {
                            ui.horizontal_wrapped(|ui| {
                                if ui.add_enabled(ready, egui::Button::new(format!("Switch to {}", row.label))).clicked() {
                                    input = Some(settings_wire::Edit::SwitchInput(crate::view_input::Select {
                                        epoch: saved.epoch, slot: row.slot, cycle: false,
                                    }));
                                }
                                if row.can_cycle && ui.add_enabled(ready, egui::Button::new("Cycle saved inputs")).clicked() {
                                    input = Some(settings_wire::Edit::SwitchInput(crate::view_input::Select {
                                        epoch: saved.epoch, slot: row.slot, cycle: true,
                                    }));
                                }
                                if ui.add_enabled(saved.read_ready && self.pending_settings.is_none(),
                                    egui::Button::new("Check available inputs")).clicked() {
                                    input = Some(settings_wire::Edit::ScanInput(crate::view_input::Select {
                                        epoch: saved.epoch, slot: row.slot, cycle: false,
                                    }));
                                }
                                let remove = ui.add_enabled(ready && row.can_remove, egui::Button::new("Remove saved target"));
                                if remove.clicked() {
                                    input = Some(settings_wire::Edit::RemoveInput(crate::view_input::Select {
                                        epoch: saved.epoch, slot: row.slot, cycle: false,
                                    }));
                                } else if !row.can_remove {
                                    remove.on_disabled_hover_text("Clear the target's shortcut or repair its input group before removing it.");
                                }
                            });
                        }
                        if ready && !saved.read_ready {
                            ui.weak("Turn off OLED protection and let any brightness restoration finish before checking inputs.");
                        }
                        if ui.add_enabled(saved.add_ready && self.pending_settings.is_none(),
                            egui::Button::new("Find monitors to add an input")).clicked()
                        {
                            input = Some(settings_wire::Edit::DiscoverInputMonitors);
                        }
                        if let Some(monitors) = &saved.monitors {
                            if monitors.labels.is_empty() { ui.weak("No uniquely identified monitors were found."); }
                            for (slot, label) in monitors.labels.iter().enumerate() {
                                if ui.add_enabled(saved.add_ready && self.pending_settings.is_none(),
                                    egui::Button::new(format!("Check inputs on {label}"))).clicked()
                                {
                                    input = Some(settings_wire::Edit::ScanDiscoveredMonitor(crate::view_input::SelectMonitor {
                                        listing: monitors.listing, slot: slot as u8,
                                    }));
                                }
                            }
                        }
                        if let Some(catalog) = &saved.catalog {
                            if let Some(monitor) = &catalog.new_target {
                                ui.label(format!("Available inputs on {monitor}"));
                            } else if let Some(target) = saved.rows.iter().find(|row| row.slot == catalog.slot) {
                                ui.label(format!("Available inputs for {}", target.label));
                            }
                            ui.weak("Reported at the last check. This did not switch the monitor.");
                            ui.horizontal_wrapped(|ui| {
                                for (choice, &code) in catalog.inputs.iter().enumerate() {
                                    let label = crate::inputs::input_code_label(code);
                                    if catalog.assignable {
                                        if ui.add_enabled(ready, egui::Button::new(format!("Use {label} for this target"))).clicked() {
                                            input = Some(settings_wire::Edit::AssignInput(crate::view_input::AssignInput {
                                                listing: catalog.id, choice: choice as u8,
                                            }));
                                        }
                                    } else { ui.label(label); }
                                }
                            });
                        }
                    }
                    if let Some(input) = input { self.request_settings([0; 32], input); }

                    if let Some((rules, scope)) = self.snapshot.oled_rules.as_ref().zip(self.snapshot.oled_scope) {
                        let ready = scope.writable && self.pending_settings.is_none();
                        use crate::view_oled_rules::{Intent, ScreenChange};
                        let screen = rules.render_screens(ui, ready, scope.revision).and_then(|screen| match screen {
                            ScreenChange::Edit(edit) => Some(settings_wire::Edit::OledScreen(edit)),
                            ScreenChange::Remove(row) => Some(settings_wire::Edit::OledScreenRemove(row)),
                            ScreenChange::Add(_) => None,
                        });
                        if !rules.rows.is_empty() {
                            // The projected row list may be capped, the owner total is not.
                            ui.label(crate::app::settings_view::counted_label("Saved app rules", usize::from(hardware.oled_rules)));
                        }
                        let rule = rules.render(ui, ready, scope.revision).map(|change| match change {
                            Intent::Change(change) => settings_wire::Edit::OledRule(change),
                            Intent::Remove(index) => settings_wire::Edit::OledRemove(index),
                            Intent::ChooseOverrides(app) => settings_wire::Edit::OledChooseOverrides(app),
                            Intent::ScreenOverride(change) => settings_wire::Edit::OledScreenOverride(change),
                        });
                        let mut pick = None;
                        if ui.add_enabled(ready, egui::Button::new("Find displays")).clicked() {
                            pick = Some(settings_wire::Edit::OledScreensDiscover);
                        }
                        if let Some(choices) = &rules.screen_choices {
                            ui.weak("Displays found at the last check. Adding a screen saves your selection without starting protection.");
                            if choices.labels.is_empty() {
                                ui.weak("No other displays are currently eligible for blackout.");
                            }
                            for (slot, label) in choices.labels.iter().enumerate() {
                                if ui.add_enabled(ready, egui::Button::new(format!("Add {label}"))).clicked() {
                                    pick = Some(settings_wire::Edit::OledScreenAdd(crate::view_oled_rules::SelectScreen {
                                        listing: choices.listing, slot: slot as u8,
                                    }));
                                }
                            }
                        }
                        if let Some(intent) = screen.or(rule).or(pick).filter(|_| ready) {
                            self.request_settings(scope.revision, intent);
                        }
                        ui.weak("Changes are saved for the next time you enable protection.");
                    }
                    self.quick_anchor(ui, crate::app::quick_access::Destination::Oled);
                    if let Some(scope) = self.snapshot.oled_scope.filter(|_| !hardware.oled_enabled) {
                        if ui.add_enabled(scope.writable && self.pending_settings.is_none(), egui::Button::new("Find running apps")).clicked() {
                            self.request_settings(scope.revision, settings_wire::Edit::OledDiscoverApps);
                        }
                        if ui.add_enabled(scope.writable && !self.snapshot.oled_capture_pending && self.pending_settings.is_none(),
                            egui::Button::new("Pick foreground app")).clicked() {
                            self.request_settings(scope.revision, settings_wire::Edit::OledCaptureApp);
                        }
                        if self.snapshot.oled_capture_pending {
                            ui.weak("Switch to the app you want, then return within 15 seconds.");
                        } else if self.snapshot.oled_app_status.is_some_and(|status| status.capture && !status.success) {
                            ui.weak("Couldn't identify the foreground app. Try again or find a running app.");
                        }
                        if let Some(catalog) = &self.snapshot.oled_apps {
                            let mut pick = None;
                            for (index, label) in catalog.labels.iter().enumerate() {
                                if ui.add_enabled(scope.writable && self.pending_settings.is_none(),
                                    egui::Button::new(label).small()).clicked() {
                                    pick = Some(crate::view_oled_rules::SelectApp { listing: catalog.listing, slot: index as u8 });
                                }
                            }
                            if catalog.labels.is_empty() { ui.weak("No eligible new apps are running."); }
                            if catalog.more { ui.weak("Use standard Settings to search all running apps."); }
                            if let Some(pick) = pick { self.request_settings(scope.revision, settings_wire::Edit::OledAdd(pick)); }
                        }
                    }
                    if let Some(scope) = self.snapshot.oled_scope {
                        let mut playback = hardware.oled_playback_only;
                        if ui.add_enabled(scope.writable && !hardware.oled_enabled && self.pending_settings.is_none(),
                            egui::Checkbox::new(&mut playback, "Only black out during reported playback")).changed() {
                            self.request_settings(scope.revision, settings_wire::Edit::OledPlaybackOnly(playback));
                        }
                        ui.weak("Selected Blackout screens still wait for their idle timer. Windows does not identify the playback screen. Brightness controls are unchanged.");
                        if hardware.oled_playback_unavailable {
                            ui.weak("Playback status unavailable. Playback-gated blackout is paused.");
                        }
                    }
                    if let Some(scope) = self.snapshot.oled_scope.filter(|_| self.snapshot.oled_can_enable_protection) {
                        let brightness = self.snapshot.oled_rules.as_ref().is_some_and(|p| p.needs_brightness);
                        let (label, detail, action) = if brightness {
                            ("Turn on OLED protection with brightness controls",
                                "Changes brightness only on selected SDR screens. Other selected screens can use blackout. PresSense restores brightness when you return.",
                                settings_wire::Edit::OledBrightnessEnable)
                        } else {
                            ("Turn on blackout protection", "Uses your saved blackout settings without changing monitor brightness.",
                                settings_wire::Edit::OledSoftwareEnable)
                        };
                        if ui.add_enabled(self.pending_settings.is_none(), egui::Button::new(label)).clicked() {
                            self.request_settings(scope.revision, action);
                        }
                        ui.weak(detail);
                    } else if self.snapshot.oled_rules.is_some() && !hardware.oled_enabled {
                        ui.weak("Check the selected displays before turning protection on.");
                    }
                    if let Some(scope) = self.snapshot.oled_scope.filter(|_| hardware.oled_enabled) {
                        if ui.add_enabled(scope.writable && self.pending_settings.is_none(),
                            egui::Button::new("Turn off OLED protection")).clicked() {
                            self.request_settings(scope.revision, settings_wire::Edit::OledOff);
                        }
                    }
                });
            }
            if let Some(notice) = self.snapshot.tune_connection.and_then(|tune| tune.apply_notice) {
                use crate::view_tune_connection::ApplyNotice;
                ui.label(match notice {
                    ApplyNotice::Saved => "Learned draft saved. This save did not start monitoring.",
                    ApplyNotice::Rejected => "Learned draft not saved. Verify the selected display and run a fresh holdout before trying again.",
                    ApplyNotice::Unconfirmed => "Learned save was not confirmed. Quit and reopen PresSense.",
                });
            }
            if !self.settings_feedback.is_empty() { ui.label(self.settings_feedback); }
            });
        });
        self.report_tune_page(focused && tune_visible && !closing && self.close_pending.is_none());
        self.report_startup_page(focused && startup_visible && !closing && self.close_pending.is_none());
        self.report_wake_page(focused && wake_visible && !closing && self.close_pending.is_none());
        #[cfg(feature = "developer-webhooks-transport")]
        self.report_developer_page(focused && self.section == Section::Developer && !closing && self.close_pending.is_none());
        if !startup_visible && self.pending_settings.is_some_and(|pending|
            matches!(pending.edit, settings_wire::Edit::Startup(_))) {
            self.pending_settings = None;
        }
        if focused {
            if let Some(toast) = &self.snapshot.toast { toast.render(ctx); }
        }
    }

    fn presense_root_swap_complete(&mut self) {
        if let Some(edge) = self.presented_edge.take() { self.outgoing.mark_presented(edge); }
    }
}

fn owner_bootstrap<S: Read + Write>(pipe: &mut S, generation: u64) -> io::Result<usize> {
    let mut frame = Vec::new();
    frame.extend_from_slice(&generation.to_le_bytes());
    frame.push(u8::from(cfg!(debug_assertions) && std::env::var_os("PRESSENSE_FOCUS_PROBE").as_deref() == Some(std::ffi::OsStr::new("1"))));
    append_snapshot(&mut frame, &waiting())?;
    pipe.write_all(&frame)?;
    read_ready(pipe)?;
    let mut root = [0; 8];
    pipe.read_exact(&mut root)?;
    usize::try_from(u64::from_le_bytes(root)).map_err(|_| io::ErrorKind::InvalidData.into())
}

fn write_named_ready(pipe: &mut impl Write, root: usize) -> io::Result<()> {
    let mut data = [0; 9];
    data[0] = 1;
    data[1..].copy_from_slice(&(root as u64).to_le_bytes());
    pipe.write_all(&data)
}

fn view_bootstrap(pipe: &mut impl Read) -> io::Result<(u64, Snapshot, bool)> {
    let mut generation = [0; 8];
    pipe.read_exact(&mut generation)?;
    let generation = u64::from_le_bytes(generation);
    let mut flags = [0u8;1];
    pipe.read_exact(&mut flags)?;
    if flags[0] > 1 || (!cfg!(debug_assertions) && flags[0] != 0) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let snapshot = read_snapshot(pipe)?;
    if generation == 0 || snapshot != waiting() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok((generation, snapshot, flags[0] == 1))
}

struct CancelOnDrop(crate::view_peer::Cancel);
impl Drop for CancelOnDrop {
    fn drop(&mut self) { self.0.signal(); }
}

pub(crate) fn child_main(args: &[std::ffi::OsString]) -> Result<(), String> {
    let (mut pipe, _owner) = crate::view_peer::connect(args, false).map_err(|e| e.to_string())?;
    let (generation, snapshot, probe) = view_bootstrap(&mut pipe).map_err(|e| e.to_string())?;
    // Only this authenticated child builds eframe. It has no Desktop, native
    // config, sensor, CLI/MCP or review capability.
    eframe::run_native("PresSense Settings", eframe::NativeOptions::default(), Box::new(move |cc| {
        let owner_closed = Arc::new(AtomicBool::new(false));
        let closed = owner_closed.clone();
        let ctx = cc.egui_ctx.clone();
        let pending = Arc::new(Mutex::new(None));
        let received = pending.clone();
        let close_replies = Arc::new(Mutex::new(None));
        let close_received = close_replies.clone();
        let effect_result = Arc::new(Mutex::new(None));
        let effect_received = effect_result.clone();

        let cancel = CancelOnDrop(pipe.cancel());
        let mut input = pipe.clone();
        std::thread::Builder::new().name("presense-view-parent".into()).spawn(move || {
            while let Ok(frame) = read_owner_frame(&mut input, generation) {
                match frame {
                    OwnerFrame::Status(epoch, snapshot) => {
                        if let Ok(mut slot) = received.lock() { *slot = Some((epoch, snapshot)); }
                    }
                    OwnerFrame::Effect(report) => {
                        if let Ok(mut slot) = effect_received.lock() { *slot = Some(report); }
                    }
                    OwnerFrame::Close(token, response) => {
                        if let Ok(mut slot) = close_received.lock() { *slot = Some((token, response)); }
                    }
                }
                ctx.request_repaint();
            }
            closed.store(true, Ordering::Release);
            ctx.request_repaint();
        })?;
        let outgoing = Arc::new(Outgoing::default());
        let writer_out = outgoing.clone();
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let RawWindowHandle::Win32(window) = cc.window_handle()?.as_raw() else {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
        };
        write_named_ready(&mut pipe, window.hwnd.get() as usize)?;
        std::thread::Builder::new().name("presense-view-focus".into()).spawn(move || {
            while let Some(packet) = writer_out.next() {
                let sent = match packet {
                    ChildPacket::Focus(edge) => edge.write(&mut pipe),
                    ChildPacket::TunePage(page) => page.write(&mut pipe),
                    ChildPacket::StartupPage(page) => page.write_tag(TunePage::STARTUP_PREFIX, &mut pipe),
                    ChildPacket::WakePage(page) => page.write_tag(TunePage::WAKE_PREFIX, &mut pipe),
                    #[cfg(feature = "developer-webhooks-transport")]
                    ChildPacket::DeveloperPage(page) => page.write_tag(TunePage::DEVELOPER_PREFIX, &mut pipe),
                    #[cfg(feature = "developer-webhooks-transport")]
                    ChildPacket::Developer(request) => request.write(&mut pipe),
                    ChildPacket::Theme(request) => request.write(&mut pipe),
                    ChildPacket::Settings(request) => request.write(&mut pipe),
                    ChildPacket::Presented(epoch, micros) => write_presented(&mut pipe, epoch, micros),
                    ChildPacket::Close(packet) => packet.write(&mut pipe),
                };
                if sent.is_err() { pipe.cancel().signal(); break; }
            }
        })?;
        Ok(Box::new(View { snapshot, pending, owner_closed, close_replies,
            view_context: cc.egui_ctx.clone(), effects_feedback: "", effect_draft: None, effect_pending: None, effect_playing: None, effect_result,
            close_pending: None, close_approved: false, close_feedback: "", outgoing, _cancel: cancel,
            generation, focus: None, focus_epoch: 0, presented_edge: None, tune_page: None, startup_page: None, wake_page: None, probe, painted_theme: None,
            #[cfg(feature = "developer-webhooks-transport")]
            developer_page: None,
            #[cfg(feature = "developer-webhooks-transport")]
            developer_editor: Default::default(),
            #[cfg(feature = "developer-webhooks-transport")]
            developer_pending: None,
            #[cfg(feature = "developer-webhooks-transport")]
            developer_input_error: false,
            section: Section::default(), quick_jump: None, settings_find: Default::default(), about: Default::default(), sidebar_cache: Default::default(), recorder: Default::default(), shade_open: false, pending_theme: None, pending_settings: None, camera_test_deadline: None, camera_test_result: None, pending_preview: None, preview_feedback: "", timing_draft: None, notifications_draft: None, settings_feedback: "", request_id: 0, feedback: "" }))
    })).map_err(|error| error.to_string())
}

fn verify_streams() -> io::Result<()> {
    if unsafe { ps_has_view_streams() } == 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

/// Native exact-peer handshake fixture. Handles are not wired into the app.
pub(crate) fn peer_fixture_args(args: &[std::ffi::OsString]) -> Option<u32> {
    unsafe extern "C" {
        fn ps_view_peer_parent_test(exe: *const u16, nonce: *const u16, build: *const u8) -> u32;
        fn ps_view_peer_child_test(nonce: *const u16, pid: u32, birth: u64, deadline: u64, build: *const u8) -> u32;
    }
    let mode = args.first()?.to_str()?;
    if !matches!(mode, "--internal-peer-proof" | "--internal-peer-proof-child") { return None; }
    let build = crate::view_peer::build_label_digest();
    match mode {
        "--internal-peer-proof" => Some((|| {
            if args.len() != 1 { return 97; }
            let Ok(exe) = std::env::current_exe() else { return 98; };
            let exe: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
            let mut nonce = [0; 16];
            if getrandom::getrandom(&mut nonce).is_err() { return 99; }
            let nonce: Vec<u16> = hex::encode(nonce).encode_utf16().chain([0]).collect();
            unsafe { ps_view_peer_parent_test(exe.as_ptr(), nonce.as_ptr(), build.as_ptr()) }
        })()),
        "--internal-peer-proof-child" => Some((|| {
            let [_, nonce, pid, birth, deadline] = args else { return 97; };
            let Some(pid) = pid.to_str().and_then(|raw| raw.parse::<u32>().ok()) else { return 98; };
            let Some(birth) = birth.to_str().and_then(|raw| raw.parse::<u64>().ok()) else { return 98; };
            let nonce: Vec<u16> = nonce.encode_wide().chain([0]).collect();
            let Some(deadline) = deadline.to_str().and_then(|raw| raw.parse::<u64>().ok()) else { return 98; };
            unsafe { ps_view_peer_child_test(nonce.as_ptr(), pid, birth, deadline, build.as_ptr()) }
        })()),
        _ => None,
    }
}

pub(crate) fn headless_named_child(args: &[std::ffi::OsString]) -> io::Result<()> {
    let (mut pipe, _owner) = crate::view_peer::connect(args, true)?;
    let (generation, _, probe) = view_bootstrap(&mut pipe)?;
    write_named_ready(&mut pipe, 0)?;
    ViewEdge { generation, epoch: 1, focused: true, tick: 0 }.write(&mut pipe)?;
    if probe { write_presented(&mut pipe, 1, 312)?; }
    let (epoch, sample) = read_projection(&mut pipe, generation)?;
    let Some(sample) = current_projection(true, 1, (epoch, sample))
        .filter(|view| view.title == "Present fixture") else {
        return Err(io::ErrorKind::InvalidData.into());
    };
    if sample.reason.len() <= 8192 { return Err(io::ErrorKind::InvalidData.into()); }
    let before = sample.theme.ok_or(io::ErrorKind::InvalidData)?;
    let intent = theme_wire::Request { generation, focus_epoch: 1, id: 1,
        expected_revision: before.revision, theme: theme_wire::Theme::Oled };
    intent.write(&mut pipe)?;
    let (epoch, acknowledged) = read_projection(&mut pipe, generation)?;
    let Some(committed) = acknowledged.theme else { return Err(io::ErrorKind::InvalidData.into()); };
    if epoch != 1 || !acknowledged.reply.is_some_and(|reply| reply.matches(intent, before, committed)) ||
        committed.theme != theme_wire::Theme::Oled {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let projection = acknowledged.absence.ok_or(io::ErrorKind::InvalidData)?;
    use crate::app::settings_view::{ProfileEdit, TimingPatch};
    let absence = settings_wire::Request { generation, focus_epoch: 1, id: 2,
        expected_revision: projection.revision, edit: settings_wire::Edit::Profile(ProfileEdit::Timing(TimingPatch {
            absence: Some(8500), ..Default::default()
        })) };
    absence.write(&mut pipe)?;
    let (epoch, saved) = read_projection(&mut pipe, generation)?;
    let saved = saved.absence.ok_or(io::ErrorKind::InvalidData)?;
    if epoch != 1 || saved.revision != [2;32] || !saved.reply.is_some_and(|reply|
        reply.request == absence.id && reply.epoch == absence.focus_epoch &&
        reply.persisted == Some(settings_wire::Persisted { revision: saved.revision, monitor: settings_wire::MonitorUpdate::Restarting })
    ) { return Err(io::ErrorKind::InvalidData.into()); }
    let preview = settings_wire::Request { generation, focus_epoch: 1, id: 3,
        expected_revision: [2;32], edit: settings_wire::Edit::EffectPreview };
    preview.write(&mut pipe)?;
    let OwnerFrame::Effect(report) = read_owner_frame(&mut pipe, generation)? else {
        return Err(io::ErrorKind::InvalidData.into());
    };
    if report.focus_epoch != 1 || report.request != preview.id
        || report.strip.and_then(|strip| strip.frame(20)).map(|frame| frame[8][31]) != Some(5) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let verify = settings_wire::Request { generation, focus_epoch: 1, id: 4,
        expected_revision: [2;32], edit: settings_wire::Edit::VerifyCamera(crate::view_camera::Verify { listing: 1 }) };
    verify.write(&mut pipe)?;
    let (epoch, response) = read_projection(&mut pipe, generation)?;
    if epoch != verify.focus_epoch || response.camera_test_reply != Some(crate::view_camera::TestReply {
        request: verify.id, epoch, listing: 1, revision: [2;32], result: crate::view_camera::TestOutcome::Dark,
    }) { return Err(io::ErrorKind::InvalidData.into()); }
    let edit_rule = settings_wire::Request { generation, focus_epoch: 1, id: 5,
        expected_revision: [3;32], edit: settings_wire::Edit::OledRule(crate::view_oled_rules::Edit {
            index: 1, foreground: false, action: crate::oled::Action::Off, playback: None,
        }) };
    edit_rule.write(&mut pipe)?;
    let (epoch, response) = read_projection(&mut pipe, generation)?;
    if epoch != edit_rule.focus_epoch || !response.oled_scope.and_then(|scope| scope.reply)
        .is_some_and(|reply| reply.request == edit_rule.id && reply.epoch == epoch &&
            reply.persisted == Some(settings_wire::Persisted { revision: [4;32], monitor: settings_wire::MonitorUpdate::Unchanged }))
    { return Err(io::ErrorKind::InvalidData.into()); }
    ViewEdge { generation, epoch: 2, focused: false, tick: 0 }.write(&mut pipe)?;
    let token = close_wire::Token { generation, order: 6 };
    close_wire::Packet::Ask(token).write(&mut pipe)?;
    if !matches!(read_owner_frame(&mut pipe, generation)?,
        OwnerFrame::Close(seen, close_wire::Response::Close) if seen == token) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    close_wire::Packet::Leaving(token).write(&mut pipe)?;
    if !matches!(read_owner_frame(&mut pipe, generation)?,
        OwnerFrame::Close(seen, close_wire::Response::Release) if seen == token) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

pub(crate) fn headless_named_test() -> io::Result<()> {
    use std::{sync::mpsc, time::Duration};
    for generation in 1u64..=2 {
        let (process, _job, pending) = crate::view_peer::launch(true)?;
        let signaled = pending.cancel();
        let (done, still_running) = mpsc::sync_channel(1);
        let guarded = process.clone();
        let watchdog = std::thread::spawn(move || {
            if still_running.recv_timeout(Duration::from_secs(6)).is_err() {
                signaled.signal();
                unsafe { TerminateProcess(guarded.as_raw_handle(), 1); }
            }
        });
        let result: io::Result<()> = (|| {
            let mut pipe = pending.accept(&process)?;
            if owner_bootstrap(&mut pipe, generation)? != 0 { return Err(io::ErrorKind::InvalidData.into()); }
            let first = ViewEdge::read(&mut pipe)?;
            if first.generation != generation || first.epoch != 1 || !first.focused {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if std::env::var_os("PRESSENSE_FOCUS_PROBE").as_deref() == Some(std::ffi::OsStr::new("1")) {
                let mut tag = [0u8;1];
                pipe.read_exact(&mut tag)?;
                if tag != [b'L'] || read_presented(&mut pipe)? != (first.epoch, 312) {
                    return Err(io::ErrorKind::InvalidData.into());
                }
            }
            let sample = Snapshot { title: "Present fixture".into(), reason: "Synthetic frame for multi-chunk transfer. ".repeat(205), next: String::new(),
                theme: Some(theme_wire::Committed { theme: theme_wire::Theme::Dark, revision: 1 }), reply: None, theme_writable: false, range_depth: None, quick_hints: None, overview_debug: None, #[cfg(feature = "developer-webhooks-transport")] developer_events: None, updates: None, absence: None, notifications: None, toast: None, hardware: None, monitor_inputs: None, input_reply: None, setup: None, setup_reply: None, setup_draft_ready: false, display: None, display_read: None, display_check_available: false, display_groups: None, display_group_configured: false, display_group_clear_allowed: false, saver_offer: None, effect: None, effect_draft: None, tune: None, tune_connection: None, tune_draft: None, tune_draft_revision: None, tune_reply: None, camera_listing: None, camera_status: None, camera_test_reply: None, camera_selection_ready: false, shade: None, shortcuts: None, shortcuts_editable: false, oled_scope: None, oled_can_enable_protection: false, oled_rules: None, oled_apps: None, oled_app_status: None, oled_capture_pending: false, background: None, startup: None, tray_close_editable: false, settings: None };
            write_projection(&mut pipe, generation, first.epoch, &sample)?;
            let expected = theme_wire::Request::read(&mut pipe)?;
            let mut inbox = theme_wire::Inbox::default();
            if !inbox.queue(expected, generation) || inbox.take(Some((generation, first.epoch))) != Some(expected) ||
                expected.theme != theme_wire::Theme::Oled || expected.expected_revision != 1 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            // Actual owner persistence/rollback is tested separately in its
            // isolated temp-file fixtures; this branch only validates the wire.
            let committed = Snapshot { theme: Some(theme_wire::Committed { theme: expected.theme, revision: 2 }),
                reply: Some(theme_wire::Reply { request: expected.id, scope_epoch: expected.focus_epoch, persisted_revision: Some(2) }),
                absence: Some(settings_wire::Projection { revision: [1;32], writable: true, reply: None }),
                ..sample };
            write_projection(&mut pipe, generation, first.epoch, &committed)?;
            let request = settings_wire::Request::read(&mut pipe)?;
            use crate::app::settings_view::{ProfileEdit, TimingPatch};
            if request.generation != generation || request.focus_epoch != first.epoch || request.id != 2
                || request.expected_revision != [1;32]
                || request.edit != settings_wire::Edit::Profile(ProfileEdit::Timing(TimingPatch { absence: Some(8500), ..Default::default() }))
            { return Err(io::ErrorKind::InvalidData.into()); }
            let saved = Snapshot { absence: Some(settings_wire::Projection {
                revision: [2;32], writable: false, reply: Some(settings_wire::Reply {
                    request: request.id, epoch: request.focus_epoch, preview: None, shortcut_issue: None, persisted: Some(settings_wire::Persisted {
                        revision: [2;32], monitor: settings_wire::MonitorUpdate::Restarting,
                    }),
                }),
            }), ..committed };
            write_projection(&mut pipe, generation, first.epoch, &saved)?;
            let request = settings_wire::Request::read(&mut pipe)?;
            if request.generation != generation || request.id != 3 || request.focus_epoch != first.epoch
                || request.expected_revision != [2;32] || request.edit != settings_wire::Edit::EffectPreview {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let test = vec![vec![vec![5; 32]; 9]; 21];
            let report = crate::effect_preview::Report { focus_epoch: request.focus_epoch, request: request.id,
                strip: crate::effect_preview::Strip::pack(&test, 580) };
            report.write(&mut pipe, generation)?;
            let verification = settings_wire::Request::read(&mut pipe)?;
            if verification.generation != generation || verification.focus_epoch != first.epoch || verification.id != 4
                || verification.expected_revision != [2;32]
                || verification.edit != settings_wire::Edit::VerifyCamera(crate::view_camera::Verify { listing: 1 }) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let reply = Snapshot { camera_test_reply: Some(crate::view_camera::TestReply {
                request: verification.id, epoch: verification.focus_epoch, listing: 1, revision: [2;32], result: crate::view_camera::TestOutcome::Dark,
            }), ..saved };
            write_projection(&mut pipe, generation, first.epoch, &reply)?;
            let oled = settings_wire::Request::read(&mut pipe)?;
            if oled.generation != generation || oled.focus_epoch != first.epoch || oled.id != 5
                || oled.expected_revision != [3;32] || oled.edit != settings_wire::Edit::OledRule(
                    crate::view_oled_rules::Edit { index: 1, foreground: false, action: crate::oled::Action::Off, playback: None })
            { return Err(io::ErrorKind::InvalidData.into()); }
            let saved_rule = Snapshot { oled_scope: Some(settings_wire::Projection {
                revision: [4;32], writable: true, reply: Some(settings_wire::Reply {
                    request: oled.id, epoch: oled.focus_epoch, preview: None, shortcut_issue: None,
                    persisted: Some(settings_wire::Persisted { revision: [4;32], monitor: settings_wire::MonitorUpdate::Unchanged }),
                }),
            }), ..reply };
            write_projection(&mut pipe, generation, first.epoch, &saved_rule)?;
            let last = ViewEdge::read(&mut pipe)?;
            if last.generation != generation || last.epoch != 2 || last.focused {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut close = close_wire::CloseFlow::new(generation);
            let close_wire::Packet::Ask(token) = close_wire::Packet::read(&mut pipe, generation)? else {
                return Err(io::ErrorKind::InvalidData.into());
            };
            let now = std::time::Instant::now();
            if !close.request(token, now) || close.advance(now, close_wire::Gate::Ready) != Some((token, close_wire::Response::Close)) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            close_wire::write_reply(&mut pipe, token, close_wire::Response::Close)?;
            if close_wire::Packet::read(&mut pipe, generation)? != close_wire::Packet::Leaving(token)
                || !close.acknowledged_close(token, std::time::Instant::now(), close_wire::Gate::Ready, true)
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
            close_wire::write_reply(&mut pipe, token, close_wire::Response::Release)?;
            if !crate::app::resident::wait_view_exit_probe(process.as_raw_handle()) {
                return Err(io::ErrorKind::TimedOut.into());
            }
            if close.reaped(generation, false, std::time::Instant::now(), Some(token.order)) != close_wire::Gone::Quit {
                return Err(io::ErrorKind::InvalidData.into());
            }
            Ok(())
        })();
        let _ = done.send(());
        watchdog.join().map_err(|_| io::ErrorKind::Other)?;
        result?;
    }
    Ok(())
}

pub(crate) fn headless_child() -> io::Result<()> {
    verify_streams()?;
    let mut input = io::stdin().lock();
    let _ = read_snapshot(&mut input)?;
    let mut output = io::stdout().lock();
    output.write_all(&[1])?;
    output.flush()?;
    if input.read(&mut [0])? != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    output.write_all(&[2])?;
    output.flush()
}

pub(crate) fn headless_test() -> io::Result<()> {
    use std::{sync::mpsc, time::Duration};
    for _ in 0..2 {
        let (mut child, mut received) = launch(true)?;
        let sample = Snapshot { title: "Paused".into(), reason: "Test only".into(), next: "No native actions".into(), theme: None, reply: None, theme_writable: false, range_depth: None, quick_hints: None, overview_debug: None, #[cfg(feature = "developer-webhooks-transport")] developer_events: None, updates: None, absence: None, notifications: None, toast: None, hardware: None, monitor_inputs: None, input_reply: None, setup: None, setup_reply: None, setup_draft_ready: false, display: None, display_read: None, display_check_available: false, display_groups: None, display_group_configured: false, display_group_clear_allowed: false, saver_offer: None, effect: None, effect_draft: None, tune: None, tune_connection: None, tune_draft: None, tune_draft_revision: None, tune_reply: None, camera_listing: None, camera_status: None, camera_test_reply: None, camera_selection_ready: false, shade: None, shortcuts: None, shortcuts_editable: false, oled_scope: None, oled_can_enable_protection: false, oled_rules: None, oled_apps: None, oled_app_status: None, oled_capture_pending: false, background: None, startup: None, tray_close_editable: false, settings: None };
        write_snapshot(child.lifetime.as_mut().expect("initialized lifetime channel"), &sample)?;
        let (tx, rx) = mpsc::sync_channel(2);
        let reader = std::thread::spawn(move || {
            for _ in 0..2 {
                let mut byte = [0];
                let got = received.read_exact(&mut byte).map(|_| byte[0]);
                if tx.send(got).is_err() { break; }
            }
        });
        let receive = || rx.recv_timeout(Duration::from_secs(3)).map_err(|_| io::ErrorKind::TimedOut)?;
        if receive()? != 1 || child.has_exited() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // The owner keeps a handle to precisely this process while asking it
        // to exit. Dropping only the input side is the lifetime signal.
        child.lifetime.take();
        if receive()? != 2 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if unsafe { WaitForSingleObject(child.process.as_raw_handle(), 3000) } != WAIT_OBJECT_0 {
            return Err(io::ErrorKind::TimedOut.into());
        }
        reader.join().map_err(|_| io::ErrorKind::Other)?;
    }
    let (mut child, mut output) = launch(true)?;
    let sample = Snapshot { title: "Test".into(), reason: "Owner-side job handle only".into(), next: String::new(), theme: None, reply: None, theme_writable: false, range_depth: None, quick_hints: None, overview_debug: None, #[cfg(feature = "developer-webhooks-transport")] developer_events: None, updates: None, absence: None, notifications: None, toast: None, hardware: None, monitor_inputs: None, input_reply: None, setup: None, setup_reply: None, setup_draft_ready: false, display: None, display_read: None, display_check_available: false, display_groups: None, display_group_configured: false, display_group_clear_allowed: false, saver_offer: None, effect: None, effect_draft: None, tune: None, tune_connection: None, tune_draft: None, tune_draft_revision: None, tune_reply: None, camera_listing: None, camera_status: None, camera_test_reply: None, camera_selection_ready: false, shade: None, shortcuts: None, shortcuts_editable: false, oled_scope: None, oled_can_enable_protection: false, oled_rules: None, oled_apps: None, oled_app_status: None, oled_capture_pending: false, background: None, startup: None, tray_close_editable: false, settings: None };
    write_snapshot(child.lifetime.as_mut().expect("open input pipe"), &sample)?;
    let (tx, rx) = mpsc::sync_channel(1);
    let reader = std::thread::spawn(move || {
        let mut ack = [0];
        let _ = tx.send(output.read_exact(&mut ack).map(|_| ack[0]));
    });
    if rx.recv_timeout(Duration::from_secs(3)).map_err(|_| io::ErrorKind::TimedOut)?? != 1 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // Keep the pipe open: exit here must be the last owner job handle closing,
    // not graceful EOF. This is the same kernel rule on actual owner death.
    child.lifetime_job.take();
    if !crate::app::resident::wait_view_exit_probe(child.process_handle()) {
        return Err(io::ErrorKind::TimedOut.into());
    }
    reader.join().map_err(|_| io::ErrorKind::Other)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_transport_coalesces_and_encodes_only_typed_focus() {
        use std::io::Cursor;
        let latest = Latest::default();
        latest.replace(ViewEdge { generation: 3, epoch: 1, focused: true, tick: 7 });
        latest.replace(ViewEdge { generation: 3, epoch: 2, focused: false, tick: 8 });
        let last = latest.wait_next().unwrap();
        let mut fake_pipe = Vec::new();
        last.write(&mut fake_pipe).unwrap();
        assert_eq!(ViewEdge::read(Cursor::new(&fake_pipe)).unwrap(), last);
        assert!(!last.focused);
        assert!(ViewEdge::read(Cursor::new(&fake_pipe[..25])).is_err());
        fake_pipe[17] = 2;
        assert!(ViewEdge::read(Cursor::new(&fake_pipe)).is_err());
        latest.close();
        latest.replace(last);
        assert!(latest.wait_next().is_none());
    }

    #[test]
    fn quiet_blur_refocus_accepts_same_boolean_at_new_epoch() {
        let last = AtomicU64::new(0);
        assert!(accept_focus(&last, ViewEdge { generation: 7, epoch: 1, focused: true, tick: 0 }));
        let queued = Latest::default();
        queued.replace(ViewEdge { generation: 7, epoch: 2, focused: false, tick: 0 });
        queued.replace(ViewEdge { generation: 7, epoch: 3, focused: true, tick: 0 });
        assert!(accept_focus(&last, queued.wait_next().unwrap()));
        assert_eq!(last.load(Ordering::Acquire), (3 << 1) | 1);
        assert!(!accept_focus(&last, ViewEdge { generation: 7, epoch: 2, focused: false, tick: 0 }));
        assert!(!accept_focus(&last, ViewEdge { generation: 7, epoch: 3, focused: true, tick: 0 }));
    }

    #[test]
    fn setup_focus_gets_one_ready_deadline_without_an_unrelated_sensor_update() {
        use std::time::{Duration, Instant};
        let age = FocusAge::default();
        let start = Instant::now();
        let dwell = Duration::from_millis(150);
        let focus = FocusProof { scope: (3, 5), ticket: 9 };
        age.observe(Some(focus), start);
        let ready = age.ready_at(focus.scope, dwell).unwrap();
        assert_eq!(ready, start + dwell);
        let just_before = ready - Duration::from_nanos(1);
        assert!(age.held(focus.scope, just_before, dwell).is_none());
        let between_checks = ready + Duration::from_nanos(1);
        assert_eq!(age.ready_at(focus.scope, dwell).unwrap().saturating_duration_since(between_checks), Duration::ZERO);
        assert_eq!(age.held(focus.scope, between_checks, dwell), Some(focus));
        age.observe(None, ready);
        assert!(age.ready_at(focus.scope, dwell).is_none());
    }

    #[test]
    fn rapid_native_reentry_invalidates_dwell_even_for_same_child_epoch() {
        use std::time::{Duration, Instant};
        let age = FocusAge::default();
        let start = Instant::now();
        let dwell = Duration::from_millis(150);
        let original = FocusProof { scope: (3, 5), ticket: 5 };
        age.observe(Some(original), start);
        assert_eq!(age.held(original.scope, start + dwell, dwell), Some(original));
        let reentry = FocusProof { ticket: 7, ..original };
        age.observe(Some(reentry), start + dwell);
        assert!(age.held(original.scope, start + dwell, dwell).is_none());
        assert_eq!(age.held(original.scope, start + dwell + dwell, dwell), Some(reentry));
        age.observe(None, start + dwell + dwell); // no hook / no verified foreground
        assert!(age.held(original.scope, start + dwell + dwell, dwell).is_none());
    }

    #[test]
    fn startup_pane_withdrawal_precedes_buffered_confirmation() {
        use crate::app::startup_registration::Edit;
        let page = TunePage { sequence: 4, focus: 2, active: true };
        let mut bytes = Vec::new();
        page.write_tag(TunePage::STARTUP_PREFIX, &mut bytes).unwrap();
        assert_eq!(bytes[0], b'K');
        assert_eq!(TunePage::read(&bytes[1..]).unwrap(), page);
        assert!(TunePage::read(&bytes[1..bytes.len() - 1]).is_err());
        let outgoing = Outgoing::default();
        assert!(outgoing.request(ChildPacket::Settings(settings_wire::Request {
            generation: 1, focus_epoch: 2, id: 11, expected_revision: [7; 32],
            edit: settings_wire::Edit::Startup(Edit::Confirm(10)),
        })));
        let left = TunePage { sequence: 5, active: false, ..page };
        outgoing.startup_page(left);
        assert!(matches!(outgoing.next(), Some(ChildPacket::StartupPage(actual)) if actual == left));
        assert!(!left.permits((4,0),2,0));
        assert!(!page.permits((4,0),2,1)); // a queued close revokes before its owner reply
    }

    #[test]
    fn existing_window_restore_fails_closed_and_never_steals_focus_for_visible_window() {
        assert_eq!(restore_command(true, true, true, true, true, true), Some(SW_RESTORE));
        assert_eq!(restore_command(true, true, true, true, false, false), Some(SW_SHOW));
        assert_eq!(restore_command(true, true, true, true, false, true), None);
        for (current, owned, live, local) in [
            (false, true, true, true), (true, false, true, true),
            (true, true, false, true), (true, true, true, false),
        ] {
            assert_eq!(restore_command(current, owned, live, local, true, false), None);
        }
    }

    #[test]
    fn tune_page_close_and_navigation_win_over_buffered_connect_without_blur() {
        use crate::view_tune_connection::{Action, Intent, Scope};
        let outgoing = Outgoing::default();
        let page = TunePage { sequence: 4, focus: 2, active: true };
        let mut bytes = Vec::new();
        page.write(&mut bytes).unwrap();
        assert_eq!(TunePage::read(&bytes[1..]).unwrap(), page);
        assert!(TunePage::read(&bytes[1..bytes.len() - 1]).is_err());
        for action in [Action::Connect, Action::ConfirmRemoval(7)] {
            outgoing.tune_page(page);
            let old = Intent { action, page: (page.sequence, 1) };
            assert!(outgoing.request(ChildPacket::Settings(settings_wire::Request { generation: 1,
                focus_epoch: 2, id: 8, expected_revision: [0; 32],
                edit: settings_wire::Edit::TuneConnection(old) })));
            let left = TunePage { sequence: 5, active: false, ..page };
            let reentered = TunePage { sequence: 6, active: true, ..page };
            outgoing.tune_page(left);
            outgoing.tune_page(reentered);
            assert!(matches!(outgoing.next(), Some(ChildPacket::TunePage(actual)) if actual == reentered));
            assert!(page.permits(old.page, page.focus, 1));
            assert!(!page.permits(old.page, page.focus, 2));
            assert!(!left.permits(old.page, page.focus, 1));
            let Some(ChildPacket::Settings(request)) = outgoing.next() else { panic!("missing buffered Tune request"); };
            let mut bytes = Vec::new();
            request.write(&mut bytes).unwrap();
            let routed = settings_wire::Request::read(&bytes[..]).unwrap();
            let settings_wire::Edit::TuneConnection(delivered) = routed.edit else { panic!("wrong pending action"); };
            let focus = FocusProof::fixture((1, 2), 3);
            let current = Scope { focus, page: (reentered.sequence, 1), exit: 0, topology: 1, profile: [0; 32] };
            assert!(!current.accepts(delivered));
            assert!(current.accepts(Intent { action: Action::Connect, page: current.page }));
        }
        assert!(crate::tuning::Tuning::scoped_preview_seed_fixture(crate::native::DEFAULT_PROFILE));
    }

    #[test]
    fn skipped_foreground_write_retries_identical_snapshot_without_sensor_change() {
        let snapshot = Snapshot { title: "Present".into(), reason: String::new(), next: String::new(), theme: None, reply: None, theme_writable: false, range_depth: None, quick_hints: None, overview_debug: None, #[cfg(feature = "developer-webhooks-transport")] developer_events: None, updates: None, absence: None, notifications: None, toast: None, hardware: None, monitor_inputs: None, input_reply: None, setup: None, setup_reply: None, setup_draft_ready: false, display: None, display_read: None, display_check_available: false, display_groups: None, display_group_configured: false, display_group_clear_allowed: false, saver_offer: None, effect: None, effect_draft: None, tune: None, tune_connection: None, tune_draft: None, tune_draft_revision: None, tune_reply: None, camera_listing: None, camera_status: None, camera_test_reply: None, camera_selection_ready: false, shade: None, shortcuts: None, shortcuts_editable: false, oled_scope: None, oled_can_enable_protection: false, oled_rules: None, oled_apps: None, oled_app_status: None, oled_capture_pending: false, background: None, startup: None, tray_close_editable: false, settings: None };
        let mut cursor = ProjectionCursor::default();
        let skipped = cursor.stage(1, snapshot.clone(), 0).unwrap();
        assert!(cursor.stage(1, snapshot.clone(), 0).is_none());
        let retry = cursor.stage(1, snapshot.clone(), skipped.serial).unwrap();
        assert_ne!(skipped.serial, retry.serial);
        assert_eq!(skipped.snapshot, retry.snapshot);
        assert!(cursor.stage(1, snapshot.clone(), skipped.serial).is_none());
        assert!(cursor.stage(3, snapshot, skipped.serial).is_some());
    }

    #[test]
    fn focused_current_data_is_masked_on_quiet_blur_and_refocus_until_matching_epoch() {
        let present = Snapshot { title: "Present".into(), reason: String::new(), next: String::new(), theme: None, reply: None, theme_writable: false, range_depth: None, quick_hints: None, overview_debug: None, #[cfg(feature = "developer-webhooks-transport")] developer_events: None, updates: None, absence: None, notifications: None, toast: None, hardware: None, monitor_inputs: None, input_reply: None, setup: None, setup_reply: None, setup_draft_ready: false, display: None, display_read: None, display_check_available: false, display_groups: None, display_group_configured: false, display_group_clear_allowed: false, saver_offer: None, effect: None, effect_draft: None, tune: None, tune_connection: None, tune_draft: None, tune_draft_revision: None, tune_reply: None, camera_listing: None, camera_status: None, camera_test_reply: None, camera_selection_ready: false, shade: None, shortcuts: None, shortcuts_editable: false, oled_scope: None, oled_can_enable_protection: false, oled_rules: None, oled_apps: None, oled_app_status: None, oled_capture_pending: false, background: None, startup: None, tray_close_editable: false, settings: None };
        let away = Snapshot { title: "Away".into(), reason: String::new(), next: String::new(), theme: None, reply: None, theme_writable: false, range_depth: None, quick_hints: None, overview_debug: None, #[cfg(feature = "developer-webhooks-transport")] developer_events: None, updates: None, absence: None, notifications: None, toast: None, hardware: None, monitor_inputs: None, input_reply: None, setup: None, setup_reply: None, setup_draft_ready: false, display: None, display_read: None, display_check_available: false, display_groups: None, display_group_configured: false, display_group_clear_allowed: false, saver_offer: None, effect: None, effect_draft: None, tune: None, tune_connection: None, tune_draft: None, tune_draft_revision: None, tune_reply: None, camera_listing: None, camera_status: None, camera_test_reply: None, camera_selection_ready: false, shade: None, shortcuts: None, shortcuts_editable: false, oled_scope: None, oled_can_enable_protection: false, oled_rules: None, oled_apps: None, oled_app_status: None, oled_capture_pending: false, background: None, startup: None, tray_close_editable: false, settings: None };
        assert_eq!(current_projection(true, 1, (1, present.clone())), Some(present.clone()));
        assert!(current_projection(false, 2, (1, present.clone())).is_none());
        assert!(current_projection(true, 3, (1, present)).is_none());
        assert_eq!(current_projection(true, 3, (3, away.clone())), Some(away));
    }

    #[test]
    fn live_projection_cannot_cross_session_generations() {
        let snapshot = Snapshot {
            title: "Paused".into(), reason: "Owner snapshot".into(), next: String::new(), theme: None, reply: None, theme_writable: false, range_depth: None, quick_hints: None, overview_debug: None, #[cfg(feature = "developer-webhooks-transport")] developer_events: None, updates: None, absence: None, notifications: None, toast: None, hardware: None, monitor_inputs: None, input_reply: None, setup: None, setup_reply: None, setup_draft_ready: false, display: None, display_read: None, display_check_available: false, display_groups: None, display_group_configured: false, display_group_clear_allowed: false, saver_offer: None, effect: None, effect_draft: None, tune: None, tune_connection: None, tune_draft: None, tune_draft_revision: None, tune_reply: None, camera_listing: None, camera_status: None, camera_test_reply: None, camera_selection_ready: false, shade: None, shortcuts: None, shortcuts_editable: false, oled_scope: None, oled_can_enable_protection: false, oled_rules: None, oled_apps: None, oled_app_status: None, oled_capture_pending: false, background: None, startup: None, tray_close_editable: false, settings: None
        };
        let mut fake = Vec::new();
        write_projection(&mut fake, 7, 5, &snapshot).unwrap();
        assert_eq!(read_projection(&mut &fake[..], 7).unwrap(), (5, snapshot));
        assert_eq!(read_projection(&mut &fake[..], 8).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn ready_is_required_and_rejected_after_deadline_or_cancel() {
        use std::time::Duration;
        assert!(read_ready(&mut &[][..]).is_err());
        assert!(read_ready(&mut &[2][..]).is_err());
        assert!(read_ready(&mut &[1][..]).is_ok());

        let ready = AtomicU8::new(0);
        finish_bootstrap(&ready, true, STARTUP_BUDGET - Duration::from_millis(1));
        assert_eq!(ready.load(Ordering::Acquire), 1);
        let late = AtomicU8::new(0);
        finish_bootstrap(&late, true, STARTUP_BUDGET);
        assert_eq!(late.load(Ordering::Acquire), 2);
        let canceled = AtomicU8::new(2);
        finish_bootstrap(&canceled, true, Duration::ZERO);
        assert_eq!(canceled.load(Ordering::Acquire), 2);
    }

    #[test]
    fn snapshot_advisory_update_cannot_overflow_an_existing_valid_frame() {
        let folder = tempfile::tempdir().unwrap();
        let paths = crate::native::Paths::new(folder.path().join("unused"), folder.path().into(), true);
        let info = crate::app_update_view::Information::new(&paths, false);
        let mut base = waiting();
        let bytes = serde_json::to_vec(&base).unwrap().len();
        base.reason = "i".repeat(MAX - bytes - 1);
        assert!(serde_json::to_vec(&base).unwrap().len() <= MAX);
        let mut extended = base.clone();
        extended.updates = Some(info.projection());
        assert!(serde_json::to_vec(&extended).unwrap().len() > MAX);
        let mut wire = Vec::new();
        write_snapshot(&mut wire, &extended).unwrap();
        assert_eq!(read_snapshot(&mut &wire[..]).unwrap(), base);
    }

    #[test]
    fn snapshot_bootstrap_accepts_only_bounded_typed_input() {
        let snapshot = Snapshot { title: "Monitoring off".into(), reason: "No bridge".into(), next: "Open Devices".into(), theme: None, reply: None, theme_writable: false, range_depth: None, quick_hints: None, overview_debug: None, #[cfg(feature = "developer-webhooks-transport")] developer_events: None, updates: None, absence: None, notifications: None, toast: None, hardware: None, monitor_inputs: None, input_reply: None, setup: None, setup_reply: None, setup_draft_ready: false, display: None, display_read: None, display_check_available: false, display_groups: None, display_group_configured: false, display_group_clear_allowed: false, saver_offer: None, effect: None, effect_draft: None, tune: None, tune_connection: None, tune_draft: None, tune_draft_revision: None, tune_reply: None, camera_listing: None, camera_status: None, camera_test_reply: None, camera_selection_ready: false, shade: None, shortcuts: None, shortcuts_editable: false, oled_scope: None, oled_can_enable_protection: false, oled_rules: None, oled_apps: None, oled_app_status: None, oled_capture_pending: false, background: None, startup: None, tray_close_editable: false, settings: None };
        let mut buffer = Vec::new();
        write_snapshot(&mut buffer, &snapshot).unwrap();
        assert_eq!(read_snapshot(&mut &buffer[..]).unwrap(), snapshot);
        buffer[8..12].copy_from_slice(&(MAX as u32 + 1).to_le_bytes());
        assert_eq!(read_snapshot(&mut &buffer[..]).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(read_snapshot(&mut &[][..]).is_err());
    }
}

#[cfg(test)]
#[test]
fn child_signaled_between_disconnect_checks_is_reaped_and_never_forced() {
    let now = std::time::Instant::now();
    let first = WAIT_TIMEOUT;
    let second = WAIT_OBJECT_0;
    assert_ne!(first, WAIT_OBJECT_0);
    assert!(matches!(disconnect_after_wait(second, || panic!("already exited")), Disconnect::Exited));
    assert!(matches!(disconnect_after_wait(WAIT_TIMEOUT, || Some(now)), Disconnect::Wait(until) if until == now));
    assert!(matches!(disconnect_after_wait(WAIT_TIMEOUT, || None), Disconnect::Force));
}

fn wake_check_visible(ui: &eframe::egui::Ui, status: eframe::egui::Rect, button: eframe::egui::Rect) -> bool {
    ui.is_rect_visible(status) || ui.is_rect_visible(button)
}

#[cfg(test)]
#[test]
fn wake_check_visibility_tracks_compact_scroll_even_without_heading() {
    use eframe::egui::{self, pos2, Rect};
    let ctx = egui::Context::default();
    let rect = |top, bottom| Rect::from_min_max(pos2(0., top), pos2(100., bottom));
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            let status = rect(10., 20.);
            let check = rect(30., 40.);
            ui.set_clip_rect(rect(0., 50.));
            assert!(wake_check_visible(ui, status, check));
            ui.set_clip_rect(rect(25., 45.));
            assert!(!ui.is_rect_visible(status));
            assert!(wake_check_visible(ui, status, check));
            ui.set_clip_rect(rect(45., 55.));
            assert!(!wake_check_visible(ui, status, check));
        });
    });
}

#[cfg(test)]
#[test]
fn wake_pane_reentry_outvotes_buffered_confirmation() {
    let first = TunePage { sequence: 10, focus: 3, active: true };
    let hidden = TunePage { sequence: 11, focus: 3, active: false };
    let return_to_pane = TunePage { sequence: 12, focus: 3, active: true };
    for edit in [
        settings_wire::Edit::ConfirmWakeContinuity { pane: first.sequence, ticket: 5, personal_check: true },
        settings_wire::Edit::ConfirmSleep(crate::view_wake_route::sleep_policy::Confirm { pane: first.sequence, ticket: 5 }),
    ] {
        let out = Outgoing::default();
        out.wake_page(first);
        assert!(matches!(out.next(), Some(ChildPacket::WakePage(seen)) if seen == first));
        let request = settings_wire::Request { generation: 1, focus_epoch: 3, id: 7,
            expected_revision: [1; 32], edit };
        assert!(out.request(ChildPacket::Settings(request)));
        out.wake_page(hidden);
        out.wake_page(return_to_pane);
        assert!(matches!(out.next(), Some(ChildPacket::WakePage(seen)) if seen == return_to_pane));
        assert!(matches!(out.next(), Some(ChildPacket::Settings(seen)) if seen == request));
    }
    let mut raw = Vec::new();
    return_to_pane.write_tag(TunePage::WAKE_PREFIX, &mut raw).unwrap();
    assert_eq!(raw[0], TunePage::WAKE_PREFIX);
    let seen = TunePage::read(&mut &raw[1..]).unwrap();
    assert!(!seen.permits((first.sequence, 1), first.focus, 1));
}

#[cfg(all(test, feature = "developer-webhooks-transport"))]
#[test]
fn developer_split_transport_discards_queued_confirm_when_leaving_the_same_focus_pane() {
    use crate::developer_view_wire::{Operation, Request, Scope};
    let out = Outgoing::default();
    let page = TunePage { sequence: 3, focus: 8, active: true };
    out.developer_page(page);
    assert!(out.request(ChildPacket::Developer(Request {
        scope: Scope { generation: 2, focus: 8, pane: 3 },
        id: 4, revision: 1, operation: Operation::Confirm(22),
    })));
    out.developer_page(TunePage { sequence: 4, focus: 8, active: false });
    assert!(matches!(out.next(), Some(ChildPacket::DeveloperPage(TunePage { sequence: 4, active: false, .. }))));
    out.close();
    assert!(out.next().is_none());
}
