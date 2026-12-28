//! Bounded private profile intent framing. Used only by the opt-in graphical child.
use crate::app::settings_view::ProfileEdit;
use std::io::{self, Read, Write};

pub(crate) const TAG: u8 = b'G';
const VERSION: u8 = 2;
const HEADER: usize = 60;
const MAX_BODY: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Edit {
    Profile(ProfileEdit),
    UpdateInformation(u64, crate::app_update_view::InfoEdit),
    QuickAccess(crate::app::quick_access::Intent),
    Notifications(crate::alerts::Settings),
    NotificationTheme(bool),
    OverviewDebug(bool),
    StartMonitoringAtLogin(bool),
    Startup(crate::app::startup_registration::Edit),
    OledOff,
    OledPlaybackOnly(bool),
    OledSoftwareEnable,
    OledBrightnessEnable,
    OledScreen(crate::view_oled_rules::ScreenEdit),
    OledScreenRemove(u8),
    OledScreensDiscover,
    OledScreenAdd(crate::view_oled_rules::SelectScreen),
    OledRule(crate::view_oled_rules::Edit),
    OledChooseOverrides(u8),
    OledScreenOverride(crate::view_oled_rules::ScreenOverride),
    OledRemove(u8),
    OledDiscoverApps,
    OledCaptureApp,
    OledAdd(crate::view_oled_rules::SelectApp),
    Shortcut(crate::app::shortcut_settings_view::Edit),
    CheckDisplayStatus,
    PrepareSleep(crate::view_wake_route::sleep_policy::Prepare),
    ConfirmSleep(crate::view_wake_route::sleep_policy::Confirm),
    CheckWakeRoute { pane: u64 },
    ConfirmWakeContinuity { pane: u64, ticket: u64, personal_check: bool },
    DisplayGroup(crate::display_group_owner::Edit),
    SwitchInput(crate::view_input::Select),
    ScanInput(crate::view_input::Select),
    DiscoverInputMonitors,
    ScanDiscoveredMonitor(crate::view_input::SelectMonitor),
    AssignInput(crate::view_input::AssignInput),
    RemoveInput(crate::view_input::Select),
    SetupDraft(crate::wizard::view_setup::Select),
    SetupCheck(crate::wizard::view_setup::CheckIntent),
    TuneDraft(crate::tuning::view_tune::Request),
    TuneConnection(crate::view_tune_connection::Intent),
    SaveSystemSaver(u64),
    EffectPreview,
    EffectDraft(crate::app::effects_view::Draft),
    DiscoverCameras,
    SelectCamera(crate::view_camera::Select),
    VerifyCamera(crate::view_camera::Verify),
    KeepInTrayOnClose(bool),
    Preview(PreviewAction),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum PreviewAction { Start, Cancel }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Request {
    pub generation: u64,
    pub focus_epoch: u64,
    pub id: u64,
    pub expected_revision: [u8; 32],
    pub edit: Edit,
}

impl Request {
    pub fn write(self, mut stream: impl Write) -> io::Result<()> {
        let body = serde_json::to_vec(&self.edit)?;
        if body.is_empty() || body.len() > MAX_BODY { return Err(io::ErrorKind::InvalidData.into()); }
        let mut frame = Vec::with_capacity(HEADER + body.len());
        frame.extend_from_slice(&[TAG, VERSION]);
        frame.extend_from_slice(&self.generation.to_le_bytes());
        frame.extend_from_slice(&self.focus_epoch.to_le_bytes());
        frame.extend_from_slice(&self.id.to_le_bytes());
        frame.extend_from_slice(&self.expected_revision);
        frame.extend_from_slice(&(body.len() as u16).to_le_bytes());
        frame.extend_from_slice(&body);
        stream.write_all(&frame)
    }

    pub fn read(mut stream: impl Read) -> io::Result<Self> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid typed Settings intent");
        let mut header = [0; HEADER];
        stream.read_exact(&mut header)?;
        if header[..2] != [TAG, VERSION] { return Err(invalid()); }
        let take = |offset| u64::from_le_bytes(header[offset..offset + 8].try_into().expect("bounded header"));
        let generation = take(2);
        let focus_epoch = take(10);
        let id = take(18);
        let expected_revision = header[26..58].try_into().expect("bounded revision");
        let length = u16::from_le_bytes(header[58..60].try_into().expect("bounded length")) as usize;
        if generation == 0 || focus_epoch == 0 || id == 0 || length == 0 || length > MAX_BODY {
            return Err(invalid());
        }
        let mut data = [0; MAX_BODY];
        stream.read_exact(&mut data[..length])?;
        let edit = serde_json::from_slice(&data[..length]).map_err(|_| invalid())?;
        Ok(Self { generation, focus_epoch, id, expected_revision, edit })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Projection {
    pub revision: [u8; 32],
    pub writable: bool,
    pub reply: Option<Reply>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reply {
    pub request: u64,
    pub epoch: u64,
    pub persisted: Option<Persisted>,
    pub preview: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut_issue: Option<ShortcutIssue>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum ShortcutIssue { Occupied, Layout }

impl ShortcutIssue {
    pub fn classify(message: &str) -> Option<Self> {
        if message.contains("occupied") || message.contains("conflict") { Some(Self::Occupied) }
        else if message.contains("punctuation") { Some(Self::Layout) }
        else { None }
    }

    pub fn text(self) -> &'static str {
        match self {
            Self::Occupied => "That shortcut is already in use. Choose another combination.",
            Self::Layout => "Use standard Settings for that shortcut on this keyboard layout.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Persisted {
    pub revision: [u8; 32],
    pub monitor: MonitorUpdate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum MonitorUpdate { Unchanged, Restarting, ReloadRequested, ReloadFailed, OledRestorePending, OledRestoreFailed, OledEnabledWorker, OledSavedNotActive, ShortcutNotActive }

#[derive(Clone, Copy)]
pub(crate) enum Revision { Profile, Preferences, Protection }

impl Edit {
    pub fn revision(self) -> Revision {
        match self {
            Self::Profile(_) | Self::SwitchInput(_) | Self::ScanInput(_) | Self::DiscoverInputMonitors | Self::ScanDiscoveredMonitor(_) | Self::AssignInput(_) | Self::RemoveInput(_) | Self::SaveSystemSaver(_) | Self::EffectPreview | Self::EffectDraft(_) | Self::DiscoverCameras | Self::SelectCamera(_) | Self::VerifyCamera(_) => Revision::Profile,
            Self::OledOff | Self::OledPlaybackOnly(_) | Self::OledSoftwareEnable | Self::OledBrightnessEnable | Self::OledScreen(_) | Self::OledScreenRemove(_) | Self::OledScreensDiscover | Self::OledScreenAdd(_) | Self::OledRule(_) | Self::OledChooseOverrides(_) | Self::OledScreenOverride(_) | Self::OledRemove(_) | Self::OledDiscoverApps | Self::OledCaptureApp | Self::OledAdd(_) => Revision::Protection,
            _ => Revision::Preferences,
        }
    }
}

pub(crate) fn remember(slot: &mut Option<Reply>, reply: Reply) {
    if slot.is_none_or(|old| old.request <= reply.request) { *slot = Some(reply); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::settings_view::TimingPatch;

    #[test]
    fn overview_debug_preference_is_a_single_boolean_not_an_action() {
        let intent = Request { generation: 5, focus_epoch: 3, id: 8, expected_revision: [1; 32],
            edit: Edit::OverviewDebug(true) };
        let mut bytes = Vec::new();
        intent.write(&mut bytes).unwrap();
        assert_eq!(Request::read(&bytes[..]).unwrap(),intent);
        assert!(matches!(intent.edit.revision(),Revision::Preferences));
        assert_eq!(serde_json::to_value(intent.edit).unwrap(),serde_json::json!({"overview_debug":true}));
        for extra in [
            serde_json::json!({"overview_debug":{"enabled":true,"trace":true}}),
            serde_json::json!({"overview_debug":{"enabled":true,"share":true}}),
            serde_json::json!({"overview_debug":{"enabled":true,"webhook":"not allowed"}}),
            serde_json::json!({"overview_debug_action":"share"}),
            serde_json::json!({"overview_debug_action":"trace"}),
        ] {
            assert!(serde_json::from_value::<Edit>(extra).is_err());
        }
    }
    #[test]
    fn quick_access_wire_has_only_fixed_lifecycle_intents() {
        use crate::app::quick_access::{Intent, MonitorState};
        let proposal = Request { generation: 1, focus_epoch: 2, id: 3, expected_revision: [4; 32],
            edit: Edit::QuickAccess(Intent::Monitoring(MonitorState::Paused)) };
        let mut frame = Vec::new();
        proposal.write(&mut frame).unwrap();
        assert_eq!(Request::read(&frame[..]).unwrap(), proposal);
        for body in [
            &br#"{"quick_access":{"monitoring":{"port":"COM9"}}}"#[..],
            &br#"{"quick_access":{"quit":{"force":true}}}"#[..],
        ] {
            frame[58..60].copy_from_slice(&(body.len() as u16).to_le_bytes());
            frame.truncate(HEADER);
            frame.extend_from_slice(body);
            assert!(Request::read(&frame[..]).is_err());
        }
    }

    #[test]
    fn generated_group_intents_have_no_path_or_output_arguments() {
        use crate::display_group_owner::Edit as Group;
        for edit in [Group::UseAllDetected, Group::ClearGroup] {
            let request = Request { generation: 1, focus_epoch: 2, id: 3, expected_revision: [4; 32],
                edit: Edit::DisplayGroup(edit) };
            let mut wire = Vec::new();
            request.write(&mut wire).unwrap();
            assert_eq!(Request::read(&wire[..]).unwrap(), request);
            let body = br#"{"display_group":{"use_all_detected":{"path":"evil","outputs":["fake"]}}}"#;
            wire[58..60].copy_from_slice(&(body.len() as u16).to_le_bytes());
            wire.truncate(HEADER);
            wire.extend_from_slice(body);
            assert!(Request::read(&wire[..]).is_err());
        }
    }

    #[test]
    fn notifications_use_one_fixed_rule_matrix_with_no_action_fields() {
        let original = Request { generation: 1, focus_epoch: 1, id: 4,
            expected_revision: [3; 32], edit: Edit::Notifications(Default::default()) };
        let mut wire = Vec::new();
        original.write(&mut wire).unwrap();
        assert_eq!(Request::read(&wire[..]).unwrap(), original);
        let mut wrong = vec![serde_json::json!({}); 9];
        wrong[0] = serde_json::json!({"script":"never accepted"});
        let body = serde_json::to_vec(&serde_json::json!({"notifications": wrong})).unwrap();
        wire[58..60].copy_from_slice(&(body.len() as u16).to_le_bytes());
        wire.truncate(HEADER);
        wire.extend(body);
        assert!(Request::read(&wire[..]).is_err());
    }

    #[test]
    fn profile_intent_rejects_unbounded_truncated_or_generic_command_payloads() {
        let original = Request { generation: 3, focus_epoch: 2, id: 1, expected_revision: [5; 32],
            edit: Edit::Profile(ProfileEdit::Timing(TimingPatch { absence: Some(8500), ..Default::default() })) };
        let mut wire = Vec::new();
        original.write(&mut wire).unwrap();
        assert_eq!(Request::read(&wire[..]).unwrap(), original);
        assert!(Request::read(&wire[..wire.len() - 1]).is_err());
        wire[58..60].copy_from_slice(&((MAX_BODY + 1) as u16).to_le_bytes());
        assert!(Request::read(&wire[..]).is_err());
        let payload = br#"{"timing":{"arbitrary_path":"never permitted"}}"#;
        wire[58..60].copy_from_slice(&(payload.len() as u16).to_le_bytes());
        wire.truncate(HEADER);
        wire.extend_from_slice(payload);
        assert!(Request::read(&wire[..]).is_err());
    }
}

