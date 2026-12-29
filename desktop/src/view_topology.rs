//! Owner-only physical topology evidence. Captured on a bounded worker,
//! never inside the GUI pump or serialized to the view.
use std::{sync::{Mutex, mpsc}, time::{Duration, Instant}};

const MAX_PATHS: usize = 16;
const BLACKOUT_CAPABLE: u32 = 8;
const KNOWN_SDR: u32 = 2 | 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialOrd, Ord, PartialEq, Eq)]
struct Path {
    source: [u16; 32],
    target: [u16; 128],
    width: u32,
    height: u32,
    refresh_numerator: u32,
    refresh_denominator: u32,
    flags: u32,
}

const EMPTY: Path = Path {
    source: [0; 32], target: [0; 128], width: 0, height: 0,
    refresh_numerator: 0, refresh_denominator: 0, flags: 0,
};

unsafe extern "C" {
    fn ps_view_active_display_paths(out: *mut Path, capacity: usize, check_blackout: i32) -> usize;
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct DisplayPaths(Vec<Path>);

pub(crate) struct ScreenReading {
    pub id: String,
    pub label: Option<String>,
    pub blackout: bool,
}

impl DisplayPaths {
    #[cfg(all(test, windows))]
    pub(crate) fn fixture_single(name: &str) -> Self {
        Self::fixture_routes(&[(1, name)])
    }

    #[cfg(all(test, windows))]
    pub(crate) fn fixture_routes(routes: &[(u16, &str)]) -> Self {
        let paths = routes.iter().map(|&(source, name)| {
            let mut path = Path { width: 3840, height: 2160, refresh_numerator: 60, refresh_denominator: 1, ..EMPTY };
            path.source[0] = source;
            for (dst, src) in path.target.iter_mut().zip(name.encode_utf16()) { *dst = src; }
            path
        }).collect();
        Self::verified(paths).unwrap()
    }
    pub fn count(&self) -> u8 { self.0.len() as u8 }

    // Only the owner receives target identity. The child gets friendly labels
    // and catalog slots, never connector/device paths.
    pub(crate) fn screen_reading(&self) -> Vec<ScreenReading> {
        fn decode(field: &[u16]) -> Option<String> {
            let end = field.iter().position(|unit| *unit == 0)?;
            let text = String::from_utf16(&field[..end]).ok()?;
            (text.is_ascii() && !text.is_empty()).then_some(text)
        }
        self.0.iter().filter_map(|path| {
            let id = decode(&path.target)?;
            let label = decode(&path.source)
                .and_then(|source| source.strip_prefix(r"\\.\DISPLAY")?.parse::<u16>().ok())
                .filter(|number| *number > 0)
                .map(|number| format!("Display {number} ({} x {})", path.width, path.height));
            Some(ScreenReading { id, label, blackout: path.flags & BLACKOUT_CAPABLE != 0 })
        }).collect()
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn covers_target_uniquely(&self, target: &str) -> bool {
        self.0.iter().filter(|path| {
            let end = path.target.iter().position(|unit| *unit == 0).unwrap_or(path.target.len());
            String::from_utf16(&path.target[..end]).is_ok_and(|name| target.eq_ignore_ascii_case(&name))
        }).count() == 1
    }

    pub fn covers_ids(&self, selected: &[String]) -> bool {
        selected.len() == self.0.len() && self.contains_ids(selected)
    }

    pub fn contains_ids(&self, selected: &[String]) -> bool {
        self.contains_when(selected, |_| true)
    }

    pub fn contains_blackout_ids(&self, selected: &[String]) -> bool {
        self.contains_when(selected, |path| path.flags & BLACKOUT_CAPABLE != 0)
    }

    pub fn supports_oled(&self, all: &[String], sdr: &[String]) -> bool {
        self.contains_blackout_ids(all) && (sdr.is_empty() || self.contains_when(sdr,
            |path| path.flags & (BLACKOUT_CAPABLE | KNOWN_SDR) == BLACKOUT_CAPABLE | KNOWN_SDR))
    }

    fn contains_when(&self, selected: &[String], enabled: impl Fn(&Path) -> bool) -> bool {
        if selected.is_empty() || selected.len() > self.0.len() { return false; }
        let targets: Option<Vec<_>> = self.0.iter().filter(|path| enabled(path)).map(|path| {
            let end = path.target.iter().position(|unit| *unit == 0)?;
            String::from_utf16(&path.target[..end]).ok()
        }).collect();
        let Some(targets) = targets else { return false; };
        let mut remaining = (1u32 << targets.len()) - 1;
        selected.iter().all(|id| {
            let Some((slot, _)) = targets.iter().enumerate()
                .find(|(slot, target)| (remaining & (1 << slot)) != 0 && id.eq_ignore_ascii_case(target))
                else { return false; };
            remaining &= !(1 << slot);
            true
        })
    }

    fn capture(check_blackout: bool) -> Option<Self> {
        let mut paths = [EMPTY; MAX_PATHS];
        let count = unsafe { ps_view_active_display_paths(paths.as_mut_ptr(), MAX_PATHS, i32::from(check_blackout)) };
        Self::verified(paths.get(..count)?.to_vec())
    }

    fn verified(mut paths: Vec<Path>) -> Option<Self> {
        if paths.is_empty() || paths.len() > MAX_PATHS { return None; }
        paths.sort_unstable();
        let valid = paths.iter().enumerate().all(|(i, path)| {
            path.source[0] != 0 && path.target[0] != 0
                && path.width > 0 && path.height > 0 && path.refresh_denominator > 0
                // Explicit physical actions in this lane do not support
                // cloned or ambiguous outputs, even at matching resolution.
                && path.flags & 1 == 0
                && !paths[..i].iter().any(|old| old.source == path.source || old.target == path.target)
        });
        valid.then_some(Self(paths))
    }
}

// A hung driver call owns only this flight slot: no owner queue, settings
// writer lock, file pin, pending transaction, or resident pump waits on it.
struct CaptureFlight(Mutex<()>);

impl CaptureFlight {
    const fn new() -> Self { Self(Mutex::new(())) }

    fn read<T: Send + 'static>(
        &'static self, until: Instant, capture: impl FnOnce() -> Option<T> + Send + 'static,
    ) -> Option<T> {
        let (result, receiver) = mpsc::sync_channel(1);
        std::thread::Builder::new().name("settings display topology".into()).spawn(move || {
            let value = self.0.try_lock().ok().and_then(|_slot| {
                (Instant::now() < until).then(capture).flatten()
            });
            let _ = result.send(value);
        }).ok()?;
        receiver.recv_timeout(until.checked_duration_since(Instant::now())?).ok().flatten()
    }
}

static FLIGHT: CaptureFlight = CaptureFlight::new();

pub(crate) fn bounded_capture(until: Instant) -> Option<DisplayPaths> {
    FLIGHT.read(until, || DisplayPaths::capture(false))
}

pub(crate) fn bounded_blackout_capture(until: Instant) -> Option<DisplayPaths> {
    FLIGHT.read(until, || DisplayPaths::capture(true))
}

pub(crate) struct Proof {
    observed: Instant,
    #[cfg(test)]
    fixture_now: Option<Instant>,
}

impl Proof {
    #[cfg(test)]
    pub(crate) fn test_at(observed: Instant) -> Self { Self { observed, fixture_now: None } }

    #[cfg(test)]
    pub(crate) fn fixture_age(age: Duration) -> Self {
        let now = Instant::now();
        Self { observed: now - age, fixture_now: Some(now) }
    }

    pub fn match_reads(before: DisplayPaths, after: DisplayPaths, observed: Instant) -> Option<Self> {
        (before == after).then_some(Self {
            observed,
            #[cfg(test)]
            fixture_now: None,
        })
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    pub(crate) fn deadline(&self) -> Instant { self.observed + Duration::from_millis(100) }

    pub fn recent(&self, now: Instant) -> bool {
        #[cfg(test)]
        let now = self.fixture_now.unwrap_or(now);
        now.checked_duration_since(self.observed).is_some_and(|elapsed| elapsed <= Duration::from_millis(100))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oled_topology_read_times_out_while_single_native_flight_stays_fenced() {
        static FLIGHT: CaptureFlight = CaptureFlight::new();
        let (entered, observe) = mpsc::channel();
        let (resume, gate) = mpsc::channel();
        let waiter = std::thread::spawn(move || FLIGHT.read(Instant::now() + Duration::from_millis(250), move || {
            entered.send(()).ok()?;
            gate.recv_timeout(Duration::from_secs(2)).ok()?;
            Some(1)
        }));
        observe.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(waiter.join().unwrap(), None);
        assert_eq!(FLIGHT.read(Instant::now() + Duration::from_secs(1), || Some(2)), None);
        resume.send(()).unwrap();
    }

    fn route(source: u16, target: u16) -> Path {
        let mut route = Path { width: 3840, height: 2160, refresh_numerator: 120, refresh_denominator: 1, ..EMPTY };
        route.source[0] = source;
        route.target[0] = target;
        route
    }

    #[test]
    fn screen_read_uses_windows_display_name_not_route_or_target_order() {
        fn field<const N: usize>(text: &str) -> [u16; N] {
            let mut encoded = [0; N];
            for (index, value) in text.encode_utf16().enumerate() { encoded[index] = value; }
            encoded
        }
        let a = Path { source: field(r"\\.\DISPLAY2"), target: field("opaque-target-a"),
            flags: BLACKOUT_CAPABLE, ..route(1, 2) };
        let b = Path { source: field("unknown-name"), target: field("opaque-target-b"),
            ..route(2, 3) };
        let read = DisplayPaths::verified(vec![b, a]).unwrap().screen_reading();
        let display = &read.iter().find(|entry| entry.id == "opaque-target-a").unwrap();
        assert_eq!(display.label.as_deref(), Some("Display 2 (3840 x 2160)"));
        assert!(display.blackout);
        let unknown = &read.iter().find(|entry| entry.id == "opaque-target-b").unwrap();
        assert_eq!(unknown.label, None);
        assert!(!unknown.blackout);
    }

    #[test]
    fn software_cover_requires_positive_native_eligibility_for_every_selected_target() {
        let mut sdr = route(1, b'A' as u16);
        sdr.flags |= BLACKOUT_CAPABLE;
        let without_bounds_or_support = route(2, b'B' as u16);
        let snapshot = DisplayPaths::verified(vec![sdr, without_bounds_or_support]).unwrap();
        assert!(snapshot.contains_ids(&["A".into(), "B".into()]));
        assert!(snapshot.contains_blackout_ids(&["A".into()]));
        assert!(!snapshot.contains_blackout_ids(&["A".into(), "B".into()]));
        assert!(!snapshot.contains_blackout_ids(&["B".into()]));
    }

    #[test]
    fn oled_mixed_mode_requires_sdr_only_for_brightness_targets() {
        let a = Path { flags: BLACKOUT_CAPABLE | KNOWN_SDR, ..route(1, b'A' as u16) };
        let b = Path { flags: BLACKOUT_CAPABLE | 2, ..route(2, b'B' as u16) };
        let all = vec![String::from("A"), String::from("B")];
        let paths = DisplayPaths::verified(vec![a, b]).unwrap();
        assert!(paths.supports_oled(&all, &[String::from("A")]));
        assert!(paths.supports_oled(&all, &[]));
        assert!(!paths.supports_oled(&all, &[String::from("B")]));
        let unknown = Path { flags: BLACKOUT_CAPABLE | 4, ..a };
        assert!(!DisplayPaths::verified(vec![unknown, b]).unwrap().supports_oled(&all, &[String::from("A")]));
        assert!(Proof::match_reads(paths, DisplayPaths::verified(vec![unknown, b]).unwrap(), Instant::now()).is_none());
    }

    #[test]
    fn same_endpoint_paths_do_not_prove_a_different_middle_selection() {
        let endpoints = || DisplayPaths::verified(vec![route(1, b'A' as u16), route(2, b'C' as u16)]).unwrap();
        let selected = vec![String::from("A"), String::from("B")];
        assert!(!endpoints().covers_ids(&selected));
        assert!(!endpoints().contains_ids(&selected));
        assert!(endpoints().contains_ids(&["A".into()]));
        assert!(!endpoints().contains_ids(&[]));
        assert!(Proof::match_reads(endpoints(), endpoints(), Instant::now()).is_some());
        assert!(endpoints().covers_ids(&[String::from("c"), String::from("a")]));
        assert!(!endpoints().covers_ids(&[String::from("a"), String::from("A")]));
        assert!(!DisplayPaths::verified(vec![route(1, b'A' as u16), route(2, b'a' as u16)]).unwrap()
            .covers_ids(&[String::from("A"), String::from("C")]));
    }

    #[test]
    fn topology_proof_rejects_same_mode_connector_swap_clone_and_old_evidence() {
        let now = Instant::now();
        let a = route(1, 2); let b = route(3, 4);
        assert!(Proof::match_reads(DisplayPaths::verified(vec![a, b]).unwrap(),
            DisplayPaths::verified(vec![a, route(3, 5)]).unwrap(), now).is_none());
        assert!(DisplayPaths::verified(vec![a, route(1, 5)]).is_none());
        assert!(DisplayPaths::verified(vec![a, Path { flags: 1, ..b }]).is_none());
        let proof = Proof::match_reads(DisplayPaths::verified(vec![a, b]).unwrap(),
            DisplayPaths::verified(vec![b, a]).unwrap(), now).unwrap();
        assert!(proof.recent(now));
        assert!(!proof.recent(now + Duration::from_millis(101)));
    }
}
