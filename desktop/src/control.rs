#[path = "oled_change.rs"]
pub mod oled_change;
pub use oled_change::OledChange;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
pub const BUILD: &str = match option_env!("PRESSENSE_BUILD_ID") {
    Some(id) => id,
    None => "development",
};
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

macro_rules! commands {
    ($($variant:ident, $name:literal, $kind:ident, $description:literal;)*) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
        pub enum Command { $(#[serde(rename=$name)] $variant,)* }
        impl Command {
            pub const ALL:&'static [Self]=&[$(Self::$variant,)*];
            pub fn name(self)->&'static str {match self {$(Self::$variant=>$name,)*}}
            pub fn kind(self)->Kind {match self {$(Self::$variant=>Kind::$kind,)*}}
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
commands! {
 Version,"version",Local,"Show package and protocol versions.";
 Capabilities,"capabilities",Local,"List commands and prerequisites for this platform.";
 Doctor,"doctor",Local,"Check for sibling binaries without opening devices.";
 Status,"status",Read,"Show desktop monitoring status without occupancy.";
 Desktop,"desktop status",Read,"Check the paired desktop session.";
 Monitor,"monitor status",Read,"Show requested monitoring state without occupancy.";
 Pause,"monitor pause",Control,"Pause an existing monitor without releasing the radar.";
 Resume,"monitor resume",Control,"Resume an existing paused monitor.";
 Awake,"display awake status",Read,"Show this desktop's timed display request.";
 Acquire,"display awake acquire",Control,"Hold a Windows display request for 1 to 900 seconds.";
 Release,"display awake release",Control,"Release only the matching timed request.";
 Config,"config show",Read,"Read saved timing and display preferences.";
 Alert,"alert list",Read,"Read saved notification rules.";
 Camera,"camera status",Read,"Show saved camera configuration without capture.";
 Lock,"lock status",Read,"Read configured lock timing without querying occupancy.";
 Saver,"saver status",Read,"Read saved absence action.";
 Display,"display status",Read,"Read saved display scope without polling monitors.";
 Group,"display group list",Read,"Read display group configuration and cached count.";
 Input,"input list",Read,"Count configured input targets without a DDC probe.";
 Radar,"radar health",Read,"Check monitor ownership without opening a sensor.";
 Firmware,"firmware inspect",Local,"Verify the bundled setup index without contacting a board.";
 Plan,"display plan",Read,"Explain the saved display policy without changing displays.";
 Wake,"display wake plan",Read,"Check saved wake prerequisites without asserting wake.";
 Verify,"firmware verify",Local,"Check both bundled firmware payloads against the setup index.";
 Open,"desktop open",Control,"Request that the existing desktop window reopen.";
 Validate,"config validate",Read,"Validate saved profile syntax using the packaged engine.";
 Replay,"radar replay",Read,"Run the built-in synthetic timeline without a device.";
 Effects,"effect list",Local,"List built-in visual effects.";
 Tune,"tune guide",Local,"Show the posture capture and verification sequence.";
 RadarList,"radar list",Proposal,"Discover connected bridges in Devices.";
 Record,"radar record",Proposal,"Trace radar for 15 seconds in Overview.";
 Decision,"review status",PlanOnly,"Check a desktop review request by ID.";
 ConfigDiff,"config diff",PlanOnly,"Compare one timing or media preference with the loaded value.";
 ConfigPlan,"config plan",PlanOnly,"Plan a change to the absence delay or media controls.";
 ConfigApply,"config apply",Proposal,"Request one absence delay or media change for desktop approval.";
 ConfigRollback,"config rollback",Proposal,"Restore the previous console profile change using its revision.";
 Capture,"tune capture",Handoff,"Capture four postures in Tune.";
 Compare,"tune compare",Handoff,"Compare the saved profile with a draft in Tune.";
 Check,"tune verify",Handoff,"Use independent verification in Tune.";
 Apply,"tune apply",Handoff,"Review prerequisites before applying in Tune.";
 Displays,"display list",Proposal,"List connected displays in Settings.";
 GroupPlan,"display group plan",Read,"Review coverage in Settings.";
 GroupApply,"display group apply",Handoff,"Select displays in Settings.";
 EffectPreview,"effect preview",Proposal,"Preview a synthetic ramp in Effects.";
 Scan,"input scan",Proposal,"Scan a selected monitor in Monitors.";
 InputPlan,"input plan",PlanOnly,"Check a saved input slot without probing hardware.";
 SaverPlan,"saver plan",Read,"Review saver availability in Settings.";
 LockPlan,"lock plan",Read,"Review lock timing in Settings.";
 AlertPlan,"alert plan",PlanOnly,"Check how many enabled timers would change.";
 AlertApply,"alert apply",Proposal,"Request one lead time for enabled warnings.";
 OledStatus,"oled status",Read,"Show OLED protection and fallback counts without naming apps or screens.";
 OledOptions,"oled options",Read,"Read cached screen and app-rule choices using session-only IDs, without names or paths.";
 OledEdit,"oled edit",Proposal,"Propose one screen, app rule or shortcut change for desktop approval.";
 OledSetup,"oled setup",Handoff,"Open OLED settings to choose screens, timers and app rules.";
 OledOn,"oled enable",Proposal,"Request protection of previously selected screens after desktop confirmation.";
 OledOff,"oled disable",Proposal,"Request restoration and stop OLED protection after desktop confirmation.";
 Cameras,"camera list",Proposal,"List cameras in Settings.";
 Identify,"firmware identify",Handoff,"Check board identity in Devices.";
 FirmwarePlan,"firmware plan",Local,"Show supported targets and required board-identification steps.";
 Recover,"firmware recover",Handoff,"Confirm recovery in Devices.";
 Start,"monitor start",Proposal,"Start monitoring from Overview.";
 Stop,"monitor stop",Proposal,"Stop monitoring in Tune to release the device.";
 Preview,"alert preview",Proposal,"Review and preview the selected channels in Settings.";
 Test,"camera test",Proposal,"Review camera permissions and run a test in Settings.";
 Switch,"input switch",Proposal,"Review detected input targets and switch in the desktop.";
 Cycle,"input cycle",Proposal,"Use the configured desktop input cycle.";
 Flash,"firmware flash",Handoff,"Confirm board identity and recovery in Devices.";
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
    LeadSeconds(u16),
    Slot(u8),
    ReviewId(String),
    Revision(u64),
    Oled(OledChange),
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
            | (ConfigPlan | ConfigDiff | ConfigApply, Some(Edit::PauseMediaOnIdle(_) | Edit::MediaPauseToggle(_)))
            | (AlertPlan | AlertApply, Some(Edit::LeadSeconds(1..=3600)))
            | (InputPlan | Scan | Switch | Cycle, Some(Edit::Slot(1..=6))) => {}
            (ConfigRollback, Some(Edit::Revision(1..))) => {}
            (OledEdit,Some(Edit::Oled(change))) if change.valid_shape()=>{}
            (Decision, Some(Edit::ReviewId(id)))
                if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) => {}
            (
                ConfigPlan | ConfigDiff | ConfigApply | AlertPlan | AlertApply | InputPlan | Scan
                | Switch | Cycle | Decision | ConfigRollback | OledEdit,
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
