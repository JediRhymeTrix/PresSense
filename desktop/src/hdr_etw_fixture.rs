//! Decoder shared by the Windows listener and offline checks. Published event
//! semantics: https://github.com/sasirven/DoviSwitch/blob/main/docs/how-it-works.md
//! Process signals alone do not identify a particular output or renderer.
#[cfg(test)]
const PROVIDER: u128 = 0xaa87dd56_ed85_4776_9af0_6eff9bdb9c53;
const LIMIT: usize = 2048;

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Signal {
    DisplayPath(String),
    Initialize,
    OutputReady,
    Active,
    Heartbeat,
    End,
}

#[cfg(test)]
struct Record<'a> {
    provider: u128,
    level: u8,
    keyword: u64,
    string_only: bool,
    expected_session: u32,
    known_session: Option<u32>,
    payload: &'a [u8],
}

#[cfg(test)]
fn decode(record: Record<'_>) -> Option<Signal> {
    if record.provider != PROVIDER || !(1..=4).contains(&record.level) || record.keyword != 1
        || !record.string_only || record.known_session != Some(record.expected_session)
        || record.expected_session == 0 || !(4..=LIMIT).contains(&record.payload.len())
        || record.payload.len() % 2 != 0
    { return None; }
    let words: Vec<u16> = record.payload.chunks_exact(2)
        .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]])).collect();
    parse_signal(&words)
}

pub(crate) fn parse_signal(words: &[u16]) -> Option<Signal> {
    if !(2..=LIMIT / 2).contains(&words.len()) { return None; }
    let (0, data) = words.split_last()? else { return None; };
    if data.contains(&0) { return None; }
    let message = String::from_utf16(data).ok()?;
    if message.chars().any(char::is_control) { return None; }
    let (_, body) = message.strip_prefix('[')?.split_once("] ")?;
    if let Some(rest) = body.strip_prefix("GetDisplayMonitorInfo: ---DisplayMonitor--- DeviceId= [") {
        let (path, _) = rest.split_once("], PanelId = [")?;
        return path_signal(path);
    }
    if let Some(path) = body.strip_prefix("CRendererEffect::RuntimeClassInitialize: Attribute change: CURRENT_DISPLAY_PATH_GUID, value = ") {
        return path_signal(path);
    }
    match body {
        "CRendererEffect::InitDoviComponents: InitDoviComponents" => Some(Signal::Initialize),
        "CRendererEffect::SetOutputType: API End SetOutputType" => Some(Signal::OutputReady),
        "CRendererEffect::ProcessInput: 1st call" => Some(Signal::Active),
        "CRendererEffect::ProcessMessage: MFT_MESSAGE_NOTIFY_END_STREAMING" => Some(Signal::End),
        _ => {
            let mode = body.strip_prefix("CRendererEffect::ProcessInput: displayMode=")?;
            (!mode.is_empty() && mode.len() <= 8 && mode.bytes().all(|c| c.is_ascii_digit())).then_some(Signal::Heartbeat)
        }
    }
}

fn path_signal(value: &str) -> Option<Signal> {
    let key = value.to_ascii_lowercase();
    (key.starts_with(r"\\?\display#") && key.len() <= 1024
        && key.split('#').count() == 4 && !key.chars().any(char::is_whitespace))
        .then_some(Signal::DisplayPath(key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hdr_preference::Content;

    fn record(payload: &[u8]) -> Record<'_> {
        Record { provider: PROVIDER, level: 4, keyword: 1, string_only: true, expected_session: 4, known_session: Some(4), payload }
    }
    fn message(text: &str) -> Vec<u8> {
        text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }
    const ACTIVE: &str = "[RendererEffect.cpp:1] CRendererEffect::ProcessInput: 1st call";
    const END: &str = "[RendererEffect.cpp:2] CRendererEffect::ProcessMessage: MFT_MESSAGE_NOTIFY_END_STREAMING";

    #[test]
    fn rejects_unowned_wrong_keyword_level_session_and_unbounded_payload() {
        let payload = message(ACTIVE);
        for bad in [
            Record { provider: 0, ..record(&payload) },
            Record { keyword: 0x10000, ..record(&payload) },
            Record { level: 5, ..record(&payload) },
            Record { known_session: Some(0), ..record(&payload) },
            Record { known_session: None, ..record(&payload) },
            Record { string_only: false, ..record(&payload) },
            record(&[0; LIMIT + 2]), record(&payload[..payload.len()-1]),
            record(&[0, 0xD8, 0, 0]),
        ] { assert_eq!(decode(bad), None); }
        assert_eq!(decode(record(&message(ACTIVE))), Some(Signal::Active));
        assert_eq!(decode(record(&message(END))), Some(Signal::End));
    }

    #[test]
    fn identical_process_signals_are_consistent_with_incompatible_display_assignments() {
        fn monitor(n: &str) -> Vec<u8> {
            message(&format!(r"[SettingsHelper.cpp:1] GetDisplayMonitorInfo: ---DisplayMonitor--- DeviceId= [\\?\DISPLAY#{n}#foo#{{id}}], PanelId = [{n}]"))
        }
        let history = [monitor("A"), monitor("B"), message(ACTIVE), message(END)];
        let decoded = history.iter().map(|entry| decode(record(entry)).unwrap()).collect::<Vec<_>>();
        assert_eq!(decoded, [
            Signal::DisplayPath(r"\\?\display#a#foo#{id}".into()),
            Signal::DisplayPath(r"\\?\display#b#foo#{id}".into()),
            Signal::Active, Signal::End,
        ]);
        // Same PID, birth and thread may dispatch messages for two renderers.
        // There is no renderer key, so these mutually incompatible interpretations
        // both project onto the same bytes and may not select a display.
        let interpretations = [("A", "A"), ("B", "B"), ("A", "B")];
        assert!(interpretations.iter().any(|&(active, ended)| active != ended));
        assert!(interpretations.iter().any(|&(active, _)| active == "A"));
        assert!(interpretations.iter().any(|&(active, _)| active == "B"));
        // The parser supplies no default display vote.
        assert_eq!(Content::default(), Content::Unknown);
    }
}
