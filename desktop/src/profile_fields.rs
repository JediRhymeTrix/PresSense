pub const DEFAULT_PROFILE: &str = include_str!("../../config.example.conf");

pub fn value<'a>(text: &'a str, key: &str) -> &'a str {
    let read = |text: &str| {
        text.lines().any(|line| {
            line.split_once('=')
                .is_some_and(|(name, _)| name.trim() == key)
        })
    };
    let text = if read(text) {
        text
    } else if key == "away_action" {
        return "os_idle";
    } else {
        DEFAULT_PROFILE
    };
    text.lines()
        .filter_map(|line| line.split_once('='))
        .find(|(name, _)| name.trim() == key)
        .map_or("", |(_, value)| {
            value.split('#').next().unwrap_or_default().trim()
        })
}

pub const MEDIA_ENABLED: &str = "pause_media_on_idle";
pub const MEDIA_RESUME: &str = "media_resume_on_return";
pub const MEDIA_RESUME_SUPPORTED: bool = cfg!(windows);
pub const MEDIA_TOGGLE: &str = "media_pause_toggle";
pub const MEDIA_SUPPORTED: bool = cfg!(any(windows, target_os = "linux"));

#[cfg(any(target_os = "linux", test))]
fn plasma_wayland(wayland: bool, desktop: &str) -> bool {
    wayland && desktop.split(':').any(|name| name == "KDE")
}

#[cfg(target_os = "linux")]
pub fn plasma_wayland_session() -> bool {
    plasma_wayland(
        std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty()),
        &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(),
    )
}

pub fn media_session_eligible() -> bool {
    #[cfg(target_os = "linux")]
    return plasma_wayland_session();
    #[cfg(not(target_os = "linux"))]
    MEDIA_SUPPORTED
}

#[cfg(test)]
#[test]
fn media_linux_requires_plasma_and_wayland() {
    assert!(plasma_wayland(true, "KDE:Plasma"));
    assert!(!plasma_wayland(false, "KDE"));
    assert!(!plasma_wayland(true, "GNOME"));
    assert!(!plasma_wayland(true, "KDE-like"));
}

pub fn media_mode(enabled: bool, toggle: bool) -> &'static str {
    if !enabled { "off" }
    else if !MEDIA_SUPPORTED { "unavailable" }
    else if toggle { "toggle" }
    else { "pause" }
}

#[cfg(any(windows, unix))]
pub fn summary(text: &str, command: crate::control::Command) -> crate::control::Answer {
    use crate::control::{Command::*, Fault};
    use serde_json::json;
    let number = |k| value(text, k).parse::<u64>().ok();
    let enabled = |k| value(text, k) == "true";
    let action = match value(text, "away_action") {
        a @ ("sleep" | "system_screensaver" | "software_shade" | "os_idle") => a,
        _ => "other",
    };
    Ok(match command {
        Config => json!({"absence_ms":number("absence_ms"),"return_ms":number("return_ms"),
            "stale_ms":number("stale_ms"),"hysteresis":number("hysteresis"),"away_action":action,
            "pause_media_on_idle":enabled(MEDIA_ENABLED),"media_pause_toggle":enabled(MEDIA_TOGGLE),
            "media_resume_on_return":enabled(MEDIA_RESUME),"media_resume_supported":MEDIA_RESUME_SUPPORTED,
            "media_resume_effective":MEDIA_RESUME_SUPPORTED && enabled(MEDIA_ENABLED) && !enabled(MEDIA_TOGGLE) && enabled(MEDIA_RESUME),
            "media_platform_supported":MEDIA_SUPPORTED,"media_session_eligible":media_session_eligible(),
            "media_mode":media_mode(enabled(MEDIA_ENABLED),enabled(MEDIA_TOGGLE))}),
        Camera => {
            json!({"enabled":enabled("camera_master"),"configured":!value(text,"camera_device").is_empty(),
            "before_sleep":enabled("camera_pre_sleep"),"before_wake":enabled("camera_pre_wake")})
        }
        Saver => json!({"away_action":action}),
        Lock => json!({"auto_lock_ms":number("auto_lock_ms")}),
        _ => return Err(Fault::Unsupported),
    })
}

#[cfg(test)]
#[test]
fn legacy_summary_uses_idle_and_omits_identifiers() {
    use crate::control::Command;
    let source = "camera_device=private-device\nabsence_ms=30000 # private-note\n";
    for c in [
        Command::Config,
        Command::Camera,
        Command::Lock,
        Command::Saver,
    ] {
        let v = summary(source, c).unwrap();
        assert!(!v.to_string().contains("private"));
    }
    let config = summary(source, Command::Config).unwrap();
    assert_eq!(config["away_action"], "os_idle");
    assert_eq!(config["absence_ms"], 30000);
    assert_eq!(config["pause_media_on_idle"], false);
    assert_eq!(config["media_pause_toggle"], false);
}

#[cfg(test)]
#[test]
fn media_summary_keeps_the_saved_choice_when_disabled() {
    let summary = summary("pause_media_on_idle=false\nmedia_pause_toggle=true\n", crate::control::Command::Config).unwrap();
    assert_eq!(summary["pause_media_on_idle"], false);
    assert_eq!(summary["media_pause_toggle"], true);
    assert_eq!(summary["media_mode"], "off");
    assert_eq!(summary["media_platform_supported"], MEDIA_SUPPORTED);
    assert_eq!(summary["media_session_eligible"], media_session_eligible());
}
