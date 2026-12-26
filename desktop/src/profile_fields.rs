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
            "stale_ms":number("stale_ms"),"hysteresis":number("hysteresis"),"away_action":action}),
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
}
