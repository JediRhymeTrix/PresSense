#[path = "oled_change.rs"]
pub mod oled_change;
pub use oled_change::OledChange;
#[path = "hdr_change.rs"]
pub mod hdr_change;
pub use hdr_change::HdrChange;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
pub const BUILD: &str = match option_env!("PRESSENSE_BUILD_ID") {
    Some(id) => id,
    None => "development",
};
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

macro_rules! commands {
    ($($variant:ident, $name:literal, $kind:ident, $mcp:ident, $description:literal;)*) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
        pub enum Command { $(#[serde(rename=$name)] $variant,)* }
        impl Command {
            pub const ALL:&'static [Self]=&[$(Self::$variant,)*];
            pub fn name(self)->&'static str {match self {$(Self::$variant=>$name,)*}}
            pub fn kind(self)->Kind {match self {$(Self::$variant=>Kind::$kind,)*}}
            pub const fn mcp_policy(self) -> McpPolicy { match self { $(Self::$variant => McpPolicy::$mcp,)* } }
            pub fn description(self)->&'static str {match self {$(Self::$variant=>$description,)*}}
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Local,
    Read,
    Control,
    Proposal,
    PlanOnly,
    Handoff,
}
// Explicit authority per command. Reading or proposing in the CLI never
// automatically gives an MCP client the same capability.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum McpPolicy {
    Hidden,
    ReadOnly,
    OwnerReview,
}

commands! {
 Version,"version",Local,ReadOnly,"Show package and protocol versions.";
 Capabilities,"capabilities",Local,ReadOnly,"List commands and prerequisites for this platform.";
 Doctor,"doctor",Local,ReadOnly,"Check for sibling binaries without opening devices.";
 Status,"status",Read,ReadOnly,"Show desktop monitoring status without occupancy.";
 Desktop,"desktop status",Read,ReadOnly,"Check the paired desktop session.";
 Monitor,"monitor status",Read,ReadOnly,"Show requested monitoring state without occupancy.";
 Pause,"monitor pause",Control,Hidden,"Pause an existing monitor without releasing the radar.";
 Resume,"monitor resume",Control,Hidden,"Resume an existing paused monitor.";
 Awake,"display awake status",Read,ReadOnly,"Show this desktop's timed display request.";
 Acquire,"display awake acquire",Control,Hidden,"Hold a Windows display request for 1 to 900 seconds.";
 Release,"display awake release",Control,Hidden,"Release only the matching timed request.";
 Config,"config show",Read,ReadOnly,"Read saved timing and display preferences.";
 Alert,"alert list",Read,ReadOnly,"Read saved notification rules.";
 Camera,"camera status",Read,ReadOnly,"Show saved camera configuration without capture.";
 Lock,"lock status",Read,ReadOnly,"Read configured lock timing without querying occupancy.";
 Saver,"saver status",Read,ReadOnly,"Read saved absence action.";
 Display,"display status",Read,ReadOnly,"Read saved display scope without polling monitors.";
 Group,"display group list",Read,ReadOnly,"Read display group configuration and cached count.";
 HdrStatus,"hdr status",Read,ReadOnly,"Read cached Windows HDR preferences without probing or exposing display or app paths.";
 HdrOptions,"hdr options",Read,ReadOnly,"Read opaque HDR display/rule options and the current revision without paths.";
 HdrEdit,"hdr edit",Proposal,OwnerReview,"Request exactly one HDR configuration or override change for local review.";
 HdrSetup,"hdr setup",Handoff,OwnerReview,"Request opening Monitors to manage the Windows HDR format preference.";
 Input,"input list",Read,ReadOnly,"Count configured input targets without a DDC probe.";
 Radar,"radar health",Read,ReadOnly,"Check monitor ownership without opening a sensor.";
 DeveloperEvents,"developer events",Read,Hidden,"Open or read an explicitly enabled local Developer Events cursor.";
 DeveloperStream,"developer stream",Read,Hidden,"Open or read a separately enabled local automation feed.";
 DeveloperMcp,"developer events mcp",Read,ReadOnly,"Open or read an explicitly enabled MCP Developer Events cursor.";
 Firmware,"firmware inspect",Local,ReadOnly,"Verify the bundled setup index without contacting a board.";
 Plan,"display plan",Read,ReadOnly,"Explain the saved display policy without changing displays.";
 Wake,"display wake plan",Read,ReadOnly,"Check saved wake prerequisites without asserting wake.";
 Verify,"firmware verify",Local,Hidden,"Check both bundled firmware payloads against the setup index.";
 Open,"desktop open",Control,Hidden,"Request that the existing desktop window reopen.";
 Validate,"config validate",Read,Hidden,"Validate saved profile syntax using the packaged engine.";
 Replay,"radar replay",Read,Hidden,"Run the built-in synthetic timeline without a device.";
 Effects,"effect list",Local,ReadOnly,"List built-in visual effects.";
 Tune,"tune guide",Local,ReadOnly,"Show the posture capture and verification sequence.";
 RadarList,"radar list",Proposal,Hidden,"Discover connected bridges in Devices.";
 Record,"radar record",Proposal,Hidden,"Trace radar for 15 seconds in Overview.";
 Decision,"review status",PlanOnly,ReadOnly,"Check a desktop review request by ID.";
 ConfigDiff,"config diff",PlanOnly,ReadOnly,"Compare one timing or media preference with the loaded value.";
 ConfigPlan,"config plan",PlanOnly,ReadOnly,"Plan a change to the absence delay or media controls.";
 ConfigApply,"config apply",Proposal,OwnerReview,"Request one absence delay or media change for desktop approval.";
 ConfigRollback,"config rollback",Proposal,Hidden,"Restore the previous console profile change using its revision.";
 Capture,"tune capture",Handoff,Hidden,"Capture four postures in Tune.";
 Compare,"tune compare",Handoff,Hidden,"Compare the saved profile with a draft in Tune.";
 Check,"tune verify",Handoff,Hidden,"Use independent verification in Tune.";
 Apply,"tune apply",Handoff,Hidden,"Review prerequisites before applying in Tune.";
 Displays,"display list",Proposal,OwnerReview,"List connected displays in Settings.";
 GroupPlan,"display group plan",Read,ReadOnly,"Review coverage in Settings.";
 GroupApply,"display group apply",Handoff,Hidden,"Select displays in Settings.";
 EffectPreview,"effect preview",Proposal,Hidden,"Preview a synthetic ramp in Effects.";
 Scan,"input scan",Proposal,Hidden,"Scan a selected monitor in Monitors.";
 InputPlan,"input plan",PlanOnly,ReadOnly,"Check a saved input slot without probing hardware.";
 SaverPlan,"saver plan",Read,ReadOnly,"Review saver availability in Settings.";
 LockPlan,"lock plan",Read,ReadOnly,"Review lock timing in Settings.";
 AlertPlan,"alert plan",PlanOnly,ReadOnly,"Check how many enabled timers would change.";
 AlertApply,"alert apply",Proposal,OwnerReview,"Request one lead time for enabled warnings.";
 OledStatus,"oled status",Read,ReadOnly,"Show OLED protection and fallback counts without naming apps or screens.";
 OledOptions,"oled options",Read,ReadOnly,"Read cached screen and app-rule choices using session-only IDs, without names or paths.";
 OledEdit,"oled edit",Proposal,OwnerReview,"Propose one screen, app rule or shortcut change for desktop approval.";
 OledSetup,"oled setup",Handoff,OwnerReview,"Open OLED settings to choose screens, timers and app rules.";
 OledOn,"oled enable",Proposal,OwnerReview,"Request protection of previously selected screens after desktop confirmation.";
 OledOff,"oled disable",Proposal,OwnerReview,"Request restoration and stop OLED protection after desktop confirmation.";
 Cameras,"camera list",Proposal,Hidden,"List cameras in Settings.";
 Identify,"firmware identify",Handoff,Hidden,"Check board identity in Devices.";
 FirmwarePlan,"firmware plan",Local,ReadOnly,"Show supported targets and required board-identification steps.";
 Recover,"firmware recover",Handoff,Hidden,"Confirm recovery in Devices.";
 Start,"monitor start",Proposal,Hidden,"Start monitoring from Overview.";
 Stop,"monitor stop",Proposal,Hidden,"Stop monitoring in Tune to release the device.";
 Preview,"alert preview",Proposal,Hidden,"Review and preview the selected channels in Settings.";
 Test,"camera test",Proposal,Hidden,"Review camera permissions and run a test in Settings.";
 Switch,"input switch",Proposal,Hidden,"Review detected input targets and switch in the desktop.";
 Cycle,"input cycle",Proposal,Hidden,"Use the configured desktop input cycle.";
 Flash,"firmware flash",Handoff,Hidden,"Confirm board identity and recovery in Devices.";
}
impl Command {
    pub fn developer(self) -> bool {
        matches!(self, Self::DeveloperEvents | Self::DeveloperStream | Self::DeveloperMcp)
    }
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub command: Command,
    pub build: String,
    pub version: String,
    pub seconds: Option<u16>,
    pub lease: Option<String>,
    pub edit: Option<Edit>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Edit {
    AbsenceMs(u32),
    PauseMediaOnIdle(bool),
    MediaPauseToggle(bool),
    MediaResumeOnReturn(bool),
    LeadSeconds(u16),
    Slot(u8),
    ReviewId(String),
    DeveloperCursor(String),
    Revision(u64),
    Oled(OledChange),
    Hdr(HdrChange),
}
impl Request {
    pub fn new(command: Command) -> Self {
        Self {
            command,
            build: BUILD.into(),
            version: VERSION.into(),
            seconds: None,
            lease: None,
            edit: None,
        }
    }
    pub fn validate(&self) -> Result<(), Fault> {
        if self.build != BUILD || self.version != VERSION {
            return Err(Fault::Mismatch);
        }
        use Command::*;
        match (self.command, &self.edit) {
            (ConfigPlan | ConfigDiff | ConfigApply, Some(Edit::AbsenceMs(1000..=3_600_000)))
            | (ConfigPlan | ConfigDiff | ConfigApply, Some(Edit::PauseMediaOnIdle(_) | Edit::MediaPauseToggle(_) | Edit::MediaResumeOnReturn(_)))
            | (AlertPlan | AlertApply, Some(Edit::LeadSeconds(1..=3600)))
            | (InputPlan | Scan | Switch | Cycle, Some(Edit::Slot(1..=6))) => {}
            (ConfigRollback, Some(Edit::Revision(1..))) => {}
            (OledEdit,Some(Edit::Oled(change))) if change.valid_shape()=>{}
            (HdrEdit,Some(Edit::Hdr(change))) if change.valid_shape()=>{}
            (command, Some(Edit::DeveloperCursor(token))) if command.developer()
                && token.len() == 32 && token.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) => {}

            (Decision, Some(Edit::ReviewId(id)))
                if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) => {}
            (
                ConfigPlan | ConfigDiff | ConfigApply | AlertPlan | AlertApply | InputPlan | Scan
                | Switch | Cycle | Decision | ConfigRollback | OledEdit | HdrEdit,
                _,
            ) => return Err(Fault::Invalid),
            (_, None) => {}
            _ => return Err(Fault::Invalid),
        }
        if match self.command {
            Command::Acquire => !matches!(self.seconds, Some(1..=900)) || self.lease.is_some(),
            Command::Release => {
                self.seconds.is_some()
                    || !self.lease.as_ref().is_some_and(|id| {
                        id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
                    })
            }
            _ => self.seconds.is_some() || self.lease.is_some(),
        } {
            return Err(Fault::Invalid);
        }
        Ok(())
    }
}
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Fault {
    Internal = 1,
    Invalid = 2,
    Unsupported = 3,
    Unavailable = 4,
    Conflict = 5,
    Denied = 6,
    Timeout = 7,
    Unknown = 8,
    Mismatch = 9,
    TooLarge = 10,
}
pub type Answer = Result<Value, Fault>;
impl Fault {
    fn missing_setup(self, name: &str) -> bool {
        self == Self::Unavailable && matches!(name, "firmware inspect" | "firmware verify")
    }
    pub fn message(self, name: &str) -> &'static str {
        if self.missing_setup(name) {
            return "Firmware setup is unavailable in this host-only package. Use a complete PresSense archive.";
        }
        if self == Self::Invalid {
            match name {
                "oled edit" => return "Use --change with one OLED JSON edit. Run pressensectl oled options for screen and app IDs. See oled.md for examples.",
                "review status" => return "Use --request with the 32 hexadecimal digits returned by the original review request.",
                _ => (),
            }
        }
        match self {
 Self::Internal=>"Internal error.",Self::Invalid=>"Invalid command or arguments. Run pressensectl --help.",
 Self::Unsupported=>"Unavailable here. Use the desktop for attended actions.",
 Self::Unavailable=>"Open the paired desktop in the same active local session and check the requested service.",
 Self::Conflict=>"State changed or another request is active. Check status.",
 Self::Denied=>"This operation is blocked by policy or session state.",
 Self::Timeout=>"No reply before the deadline.",Self::Unknown=>"Outcome unknown. Check status before retrying.",
 Self::TooLarge=>"OLED settings exceed the local reply limit. Use Settings to review the complete rules.",
 Self::Mismatch=>"Package verification failed. Check the paired build."}
    }
}
pub fn setup_warning(value: &Value) -> Option<&'static str> {
    (value.get("firmware_setup").and_then(Value::as_str) == Some("invalid"))
        .then_some("Firmware setup is invalid. Run pressensectl firmware verify and extract a complete matching archive.")
}

pub fn envelope(name: &str, result: Answer) -> Value {
    let mut data = json!({"schema_version":1,"command":name,"warnings":[]});
    match result {
        Ok(value) => {
            if let Some(warning) = setup_warning(&value) {
                data["warnings"] = json!([warning]);
            }
            data["result"] = value;
        }
        Err(e) => {
            data["error"] = json!({"code":e,"message":e.message(name),"retryable":!e.missing_setup(name) && matches!(e,Fault::Unavailable|Fault::Timeout)})
        }
    }
    data
}

#[test]
fn incompatible_owner_request_is_rejected() {
    let mut request = Request::new(Command::Status);
    assert_eq!(request.validate(), Ok(()));
    request.build.push('x');
    assert_eq!(request.validate(), Err(Fault::Mismatch));
    let mut request = Request::new(Command::Status);
    request.version.push('x');
    assert_eq!(request.validate(), Err(Fault::Mismatch));
}

#[cfg(windows)]
pub mod pipe {
    use super::*;
    type Raw = *mut std::ffi::c_void;
    extern "C" {
        fn ps_listen() -> Raw;
        fn ps_connect() -> Raw;
        fn ps_accept(pipe: Raw) -> bool;
        fn ps_connected(pipe: Raw) -> bool;
        fn ps_send(pipe: Raw, data: *const u8, len: u32) -> bool;
        fn ps_read(pipe: Raw, data: *mut u8, cap: u32, timeout: u32) -> u32;
        fn ps_close(pipe: Raw);
        pub fn ps_local_session() -> bool;
        pub fn ps_display_request(on: bool) -> bool;
    }
    pub struct Pipe(Raw);
    impl Drop for Pipe {
        fn drop(&mut self) {
            unsafe { ps_close(self.0) }
        }
    }
    impl Pipe {
        pub fn open(server: bool) -> Result<Self, Fault> {
            let raw = unsafe {
                if server {
                    ps_listen()
                } else {
                    ps_connect()
                }
            };
            if raw as isize == -1 {
                Err(Fault::Unavailable)
            } else {
                Ok(Self(raw))
            }
        }
        pub fn connected(&self) -> bool {
            unsafe { ps_connected(self.0) }
        }
        pub fn accept(&self) -> bool {
            unsafe { ps_accept(self.0) }
        }
        pub fn send(&self, item: &impl Serialize) -> Result<(), Fault> {
            let bytes = serde_json::to_vec(item).map_err(|_| Fault::Internal)?;
            if unsafe { ps_send(self.0, bytes.as_ptr(), bytes.len() as u32) } {
                Ok(())
            } else {
                Err(Fault::Unavailable)
            }
        }
        pub fn read<T: serde::de::DeserializeOwned>(&self, ms: u32) -> Result<T, Fault> {
            let mut data = vec![0; 32768];
            let n = unsafe { ps_read(self.0, data.as_mut_ptr(), 32768, ms) };
            if n == 0 {
                return Err(Fault::Timeout);
            }
            serde_json::from_slice(&data[..n as usize]).map_err(|_| Fault::Mismatch)
        }
    }
}
