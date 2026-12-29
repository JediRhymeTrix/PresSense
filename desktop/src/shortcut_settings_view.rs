//! Local shortcut recording is presentation only. Validation, registration and
//! rollback belong to the existing owner transaction.
use super::{muted, platform, shortcuts};
use eframe::egui;
use std::collections::BTreeMap;

pub(super) fn render(
    ui: &mut egui::Ui,
    recorder: &mut shortcuts::Recorder,
    draft: &mut BTreeMap<String, String>,
    hdr_visible: bool,
    hdr_registered: bool,
) -> bool {
    ui.strong("Keyboard Shortcuts");
    if !platform::SUPPORTED {
        muted(ui, "Global shortcuts are available on Windows and macOS.");
        return false;
    }
    let monitors = ui.link("Configure monitor input shortcuts").clicked();
    muted(ui, "Leave an entry empty to disable it. Use combinations such as Ctrl+Alt+F9. Valid shortcuts register automatically.");
    for (index, (key, label)) in shortcuts::FEATURES.iter().enumerate() {
        if shortcuts::supported(index) && (index != shortcuts::HDR || hdr_visible) {
            ui.horizontal_wrapped(|ui| {
                ui.label(*label);
                let value = draft.entry((*key).into()).or_default();
                recorder.capture(ui, key, value);
                if index == shortcuts::HDR && !hdr_registered && !value.trim().is_empty() {
                    ui.weak("Saved, not active");
                }
            });
        }
    }
    monitors
}


// Fixed action domain for a future private save transaction. Keeping a
// validated draft separate makes it impossible to use an arbitrary binding key.
#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Action {
    Monitoring, Camera, CameraAway, CameraReturn, KeepDisplayAwake, KeepSystemAwake,
    LockOnAbsence, DisplaySleep, Oled, MediaPause, HdrToggle,
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl Action {
    const ALL: [Self; 11] = [Self::Monitoring, Self::Camera, Self::CameraAway, Self::CameraReturn,
        Self::KeepDisplayAwake, Self::KeepSystemAwake, Self::LockOnAbsence, Self::DisplaySleep,
        Self::Oled, Self::MediaPause, Self::HdrToggle];

    pub(super) fn index(self) -> usize {
        match self {
            Self::Monitoring => 0, Self::Camera => 1, Self::CameraAway => 2, Self::CameraReturn => 3,
            Self::KeepDisplayAwake => 4, Self::KeepSystemAwake => 5, Self::LockOnAbsence => 6,
            Self::DisplaySleep => 7, Self::Oled => shortcuts::OLED, Self::MediaPause => shortcuts::MEDIA,
            Self::HdrToggle => shortcuts::HDR,
        }
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Edit {
    action: Action,
    binding: Option<Binding>,
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Binding { bytes: [u8; 48], length: u8 }

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl Binding {
    fn parse(text: &str) -> Result<Self, &'static str> {
        if text.is_empty() || text.len() > 48 || !text.is_ascii()
            || text.bytes().any(|value| value.is_ascii_control()) {
            return Err("Enter a valid shortcut.");
        }
        shortcuts::validate_chord(text)?;
        let mut bytes = [0; 48];
        bytes[..text.len()].copy_from_slice(text.as_bytes());
        Ok(Self { bytes, length: text.len() as u8 })
    }

    fn text(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.length)]).expect("validated ASCII shortcut")
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl serde::Serialize for Binding {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.text())
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl<'de> serde::Deserialize<'de> for Binding {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str> as serde::Deserialize>::deserialize(input)?;
        Self::parse(&text).map_err(serde::de::Error::custom)
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl Edit {
    pub(super) fn index(self) -> usize { self.action.index() }

    #[allow(dead_code)] // Untied to resident dispatch until registration/rollback is reviewed.
    pub(super) fn apply(
        self, current: &BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, String>, &'static str> {
        let index = self.action.index();
        if !shortcuts::supported(index) { return Err("This shortcut is not available."); }
        let key = shortcuts::FEATURES[index].0;
        let mut next = current.clone();
        if let Some(binding) = self.binding {
            next.insert(key.into(), binding.text().into());
        } else if let Some(value) = next.get_mut(key) {
            // Preserve legacy dedicated empty slots that already exist.
            value.clear();
        }
        Ok(next)
    }
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ViewState {
    assigned: [Option<Binding>; shortcuts::FEATURES.len()],
    available: u16,
    registered: u16,
}

#[cfg(all(windows, any(debug_assertions, pressense_transient)))]
impl ViewState {
    pub(crate) fn from_saved(bindings: &BTreeMap<String, String>, registered: u16) -> Self {
        Self::with_hdr(bindings, registered, false)
    }

    pub(crate) fn with_hdr(bindings: &BTreeMap<String, String>, registered: u16, hdr_visible: bool) -> Self {
        let mut available = 0;
        let assigned = std::array::from_fn(|index| {
            if shortcuts::supported(index) && (index != shortcuts::HDR || hdr_visible) { available |= 1 << index; }
            bindings.get(shortcuts::FEATURES[index].0).and_then(|key| Binding::parse(key).ok())
        });
        Self { assigned, available, registered }
    }

    pub(crate) fn render(self, ui: &mut egui::Ui, recorder: &mut shortcuts::Recorder, enabled: bool) -> Option<Edit> {
        let mut edit = None;
        ui.weak("Record or clear a shortcut. Changes save automatically. Use standard Settings for punctuation shortcuts.");
        for action in Action::ALL {
            let index = action.index();
            if self.available & (1 << index) == 0 { continue; }
            let (key, label) = shortcuts::FEATURES[index];
            let original = self.assigned[index].as_ref().map_or("", Binding::text);
            let mut value = original.to_owned();
            ui.horizontal_wrapped(|ui| {
                ui.label(label);
                if enabled && edit.is_none() {
                    recorder.capture_private(ui, key, &mut value);
                } else {
                    ui.label(if value.is_empty() { "Not assigned" } else { &value });
                }
                if !original.is_empty() && self.registered & (1 << index) == 0 { ui.weak("Saved, not active"); }
            });
            if value != original {
                edit = value.is_empty().then_some(Edit { action, binding: None })
                    .or_else(|| Binding::parse(&value).ok().map(|binding| Edit { action, binding: Some(binding) }));
            }
        }
        edit
    }
}

#[cfg(all(test, windows, any(debug_assertions, pressense_transient)))]
#[test]
fn shortcut_typed_draft_cannot_redirect_actions_or_change_other_bindings() {
    let initial = BTreeMap::from([("pause".into(), "Ctrl+Alt+K".into()),
        (shortcuts::FEATURES[shortcuts::MEDIA].0.into(), "Ctrl+Alt+F8".into())]);
    let decode = |s: &str| serde_json::from_str::<Edit>(s);
    assert!(decode(r#"{"action":"arbitrary_command","binding":"Ctrl+Alt+K"}"#).is_err());
    assert!(decode(r#"{"action":"monitoring","binding":null,"displays":[]}"#).is_err());
    assert!(decode(r#"{"action":"monitoring","binding":"Ctrl+L\n"}"#).is_err());
    assert!(decode(r#"{"action":"monitoring","binding":"Win+L"}"#).is_err());
    let edited = decode(r#"{"action":"monitoring","binding":"Shift+Tab"}"#).unwrap().apply(&initial).unwrap();
    assert_eq!(edited["pause"], "Shift+Tab");
    assert_eq!(edited[shortcuts::FEATURES[shortcuts::MEDIA].0], initial[shortcuts::FEATURES[shortcuts::MEDIA].0]);
    let cleared = decode(r#"{"action":"monitoring","binding":null}"#).unwrap().apply(&edited).unwrap();
    assert_eq!(cleared["pause"], "");
}
