use crate::telemetry::Presence;

pub const DEFAULT_PROFILE: &str = include_str!("../../../config.example.conf");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub absence: u64,
    pub return_delay: u64,
    pub stale: u64,
    pub hysteresis: u64,
    pub motion: [u8; 9],
    pub still: [u8; 9],
    pub reduced_motion: bool,
}

fn setting<'a>(profile: &'a str, key: &str) -> Option<&'a str> {
    profile.lines().find_map(|line| {
        let (name, value) = line.split_once('#').map_or(line, |(name, _)| name).split_once('=')?;
        (name.trim() == key).then(|| value.trim())
    })
}

impl Draft {
    pub fn load(profile: &str) -> Self {
        let value = |key| setting(profile, key).or_else(|| setting(DEFAULT_PROFILE, key)).unwrap_or("");
        let number = |key, low, high| value(key).parse::<u64>().unwrap_or(low).clamp(low, high);
        let gates = |key| {
            let parse = |text: &str| {
                text.split(',').map(|part| part.trim().parse::<u8>().ok().filter(|n| *n <= 100))
                    .collect::<Option<Vec<_>>>()?.try_into().ok()
            };
            parse(value(key)).or_else(|| setting(DEFAULT_PROFILE, key).and_then(parse)).unwrap_or([0; 9])
        };
        let stale = number("stale_ms", 200, 10000);
        Self {
            absence: number("absence_ms", 1000, 3_600_000),
            return_delay: number("return_ms", 0, (stale - 1).min(2000)),
            stale,
            hysteresis: number("hysteresis", 0, 30),
            motion: gates("motion"),
            still: gates("still"),
            reduced_motion: value("reduced_motion") == "true",
        }
    }

    pub fn write_into(&self, source: &str, baseline: Option<&Self>) -> String {
        let join = |bank: &[u8; 9]| bank.iter().map(u8::to_string).collect::<Vec<_>>().join(",");
        let values = [
            ("absence_ms", self.absence.to_string()),
            ("return_ms", self.return_delay.to_string()),
            ("stale_ms", self.stale.to_string()),
            ("hysteresis", self.hysteresis.to_string()),
            ("motion", join(&self.motion)),
            ("still", join(&self.still)),
            ("reduced_motion", self.reduced_motion.to_string()),
        ];
        let original = baseline.map(|base| [
            base.absence.to_string(), base.return_delay.to_string(), base.stale.to_string(),
            base.hysteresis.to_string(), join(&base.motion), join(&base.still),
            base.reduced_motion.to_string(),
        ]);
        let mut result = source.to_owned();
        for (index, (key, value)) in values.iter().enumerate() {
            if original.as_ref().is_some_and(|old| old[index] == *value) {
                continue;
            }
            let newline = if result.contains("\r\n") { "\r\n" } else { "\n" };
            let line = format!("{key}={value}");
            if let Some(existing) = result.lines().find(|l| {
                l.split_once('#').map_or(*l, |(name, _)| name)
                    .split_once('=').is_some_and(|(name, _)| name.trim() == *key)
            }) {
                let offset = existing.as_ptr() as usize - result.as_ptr() as usize;
                let length = existing.len();
                let formatted = existing.split_once('#').map_or(line.clone(), |(_, comment)| {
                    format!("{line} #{comment}")
                });
                result.replace_range(offset..offset + length, &formatted);
            } else {
                if !result.is_empty() && !result.ends_with('\n') {
                    result.push_str(newline);
                }
                result.push_str(&line);
                result.push_str(newline);
            }
        }
        result
    }

    pub fn preview_profile(&self) -> String {
        // An allowlist: the user's display, wake, camera or system policy cannot enter this file.
        self.write_into(concat!(
            "away_action=os_idle\nanimation=instant\nwake_route_port=\n",
            "linux_experimental_dpms=false\nkeep_awake_display=false\n",
            "keep_awake_system=false\nauto_lock_ms=0\ncamera_master=false\n",
            "camera_pre_sleep=false\ncamera_pre_wake=false\n",
        ), None)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Step {
    #[default]
    Sit,
    Lean,
    Away,
    Return,
    Complete,
}

impl Step {
    pub fn title(self) -> &'static str {
        match self {
            Self::Sit => "Sit normally",
            Self::Lean => "Lean back",
            Self::Away => "Step away",
            Self::Return => "Return to your seat",
            Self::Complete => "Check complete",
        }
    }

    pub fn instruction(self) -> &'static str {
        match self {
            Self::Sit => "Settle into your usual position and wait for Present.",
            Self::Lean => "Lean back as you normally would. PresSense should still see you.",
            Self::Away => "Leave the detection area. This step records itself when the absence delay expires.",
            Self::Return => "Come back and wait for Present before recording this step.",
            Self::Complete => "Review your draft and apply it when you are ready.",
        }
    }
}

#[derive(Default)]
pub struct Guide {
    pub step: Step,
    after: u64,
}

impl Guide {
    pub fn restart(&mut self, sequence: u64) {
        *self = Self { step: Step::Sit, after: sequence };
    }

    pub fn ready(&self, sequence: u64, presence: Option<Presence>) -> bool {
        sequence > self.after && match self.step {
            Step::Sit | Step::Lean | Step::Return => presence == Some(Presence::Present),
            Step::Away => presence == Some(Presence::Away),
            Step::Complete => false,
        }
    }

    pub fn observe(&mut self, sequence: u64, presence: Option<Presence>) {
        // Walking away must not require reaching for the keyboard.
        if self.step == Step::Away {
            self.record(sequence, presence);
        }
    }

    pub fn record(&mut self, sequence: u64, presence: Option<Presence>) -> bool {
        if !self.ready(sequence, presence) { return false; }
        self.after = sequence;
        self.step = match self.step {
            Step::Sit => Step::Lean,
            Step::Lean => Step::Away,
            Step::Away => Step::Return,
            Step::Return | Step::Complete => Step::Complete,
        };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_cannot_inherit_actions_and_only_changed_keys_are_saved() {
        let source = "away_action=sleep\r\ncamera_master=true\r\nkeep_awake_display=true\r\nabsence_ms=60000 # original\r\n";
        let base = Draft::load(source);
        let mut edit = base.clone();
        edit.absence = 1500;
        assert_eq!(edit.write_into(source, Some(&base)),
            "away_action=sleep\r\ncamera_master=true\r\nkeep_awake_display=true\r\nabsence_ms=1500 # original\r\n");
        let preview = edit.preview_profile();
        assert!(preview.contains("away_action=os_idle\n") && preview.contains("camera_master=false\n"));
        assert!(!preview.contains("away_action=sleep") && !preview.contains("keep_awake_display=true"));
        assert!(preview.contains("auto_lock_ms=0\n") && preview.contains("wake_route_port=\n"));
    }

    #[test]
    fn guide_requires_fresh_evidence_after_each_step() {
        use Presence::{Away, Pending, Present};
        let mut guide = Guide::default();
        assert!(guide.record(1, Some(Present)));
        assert!(!guide.record(1, Some(Present)));
        assert!(guide.record(2, Some(Present)));
        assert!(!guide.record(3, Some(Pending)));
        assert!(!guide.record(4, None));
        guide.observe(2, Some(Away));
        guide.observe(4, Some(Pending));
        assert_eq!(guide.step, Step::Away);
        guide.observe(5, Some(Away));
        assert_eq!(guide.step, Step::Return);
        assert!(!guide.record(5, Some(Present)));
        assert!(guide.record(6, Some(Present)));
        assert_eq!(guide.step, Step::Complete);
        guide.restart(40);
        assert!(!guide.record(39, Some(Present)));
    }
}
