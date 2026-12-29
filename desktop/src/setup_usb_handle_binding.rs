// Fixture for an owner-only direct serial interface transaction. No live factory is
// bound to this contract. A catalogue snapshot is not a handle identity query.
//
// Win32 route: SetupDiGetDeviceInterfaceDetailW supplies both path and devnode;
// CreateFileW receives precisely that path, never the PortName registry alias.
// Register GUID_DEVINTERFACE_COMPORT notifications BEFORE the first snapshot,
// and CM_NOTIFY_FILTER_TYPE_DEVICEHANDLE on the actual opened handle. The backend
// must latch loss/uncertainty across removal/re-add; neither watcher may be faked
// with repeated enumeration. Open/read errors and cancelled I/O retire the job.
use super::{Catalog, Row};

trait OwnerBackend {
    type Handle;
    type Observation;
    fn observe_interfaces(&mut self) -> Option<Self::Observation>;
    fn catalogue(&mut self) -> Option<Catalog>;
    fn unchanged(&mut self, observation: &Self::Observation) -> bool;
    fn open_and_observe_exact(&mut self, interface_path: &str) -> Option<Self::Handle>;
    fn usable(&mut self, handle: &Self::Handle) -> bool;
    fn sample(&mut self, handle: &mut Self::Handle) -> Option<()>;
}

fn check(backend: &mut impl OwnerBackend, reviewed: &Row) -> Option<()> {
    let observation = backend.observe_interfaces()?;
    let selected = |catalogue: Option<Catalog>| {
        catalogue.as_ref().and_then(|c| c.selected(&reviewed.port)) == Some(reviewed)
    };
    if !selected(backend.catalogue()) || !backend.unchanged(&observation) {
        return None;
    }
    let mut handle = backend.open_and_observe_exact(&reviewed.interface_path)?;
    if !selected(backend.catalogue())
        || !backend.usable(&handle)
        || !backend.unchanged(&observation)
    {
        return None;
    }
    backend.sample(&mut handle)?;
    if !selected(backend.catalogue())
        || !backend.usable(&handle)
        || !backend.unchanged(&observation)
    {
        return None;
    }
    Some(())
}

enum Scenario {
    Stable,
    AliasRemapped,
    ReplugDuringOpen,
    ReplugDuringSample,
    RemovedDuringSample,
    HandleWatchDenied,
}

struct Fake {
    scenario: Scenario,
    reviewed: Row,
    routes: Vec<String>,
    sample_count: usize,
    catalogue_count: usize,
    generation: u64,
    handle_valid: bool,
}

struct FakeHandle {
    path: String,
}

impl OwnerBackend for Fake {
    type Handle = FakeHandle;
    type Observation = u64;

    fn observe_interfaces(&mut self) -> Option<u64> {
        Some(self.generation)
    }

    fn catalogue(&mut self) -> Option<Catalog> {
        self.catalogue_count += 1;
        let mut current = self.reviewed.clone();
        if self.catalogue_count >= 2 && matches!(self.scenario, Scenario::AliasRemapped) {
            current.interface_path.push_str("-different-interface");
        }
        Some(Catalog(vec![current]))
    }

    fn unchanged(&mut self, observation: &u64) -> bool {
        self.generation == *observation
    }

    fn open_and_observe_exact(&mut self, path: &str) -> Option<FakeHandle> {
        self.routes.push(path.into());
        assert_eq!(path, self.reviewed.interface_path);
        assert_ne!(path, self.reviewed.port);
        if matches!(self.scenario, Scenario::HandleWatchDenied) {
            return None;
        }
        if matches!(self.scenario, Scenario::ReplugDuringOpen) {
            self.generation += 1;
        }
        Some(FakeHandle { path: path.into() })
    }

    fn usable(&mut self, handle: &FakeHandle) -> bool {
        self.handle_valid && handle.path == self.reviewed.interface_path
    }

    fn sample(&mut self, handle: &mut FakeHandle) -> Option<()> {
        assert_eq!(handle.path, self.reviewed.interface_path);
        self.sample_count += 1;
        if matches!(self.scenario, Scenario::ReplugDuringSample) {
            self.generation += 1;
        }
        if matches!(self.scenario, Scenario::RemovedDuringSample) {
            self.handle_valid = false;
        }
        Some(())
    }
}

fn fixture(scenario: Scenario, success: bool, samples: usize) {
    let reviewed = Row::fixture("COM42");
    let mut backend = Fake {
        scenario,
        reviewed: reviewed.clone(),
        routes: vec![],
        sample_count: 0,
        catalogue_count: 0,
        generation: 7,
        handle_valid: true,
    };
    assert_eq!(check(&mut backend, &reviewed).is_some(), success);
    assert_eq!(backend.routes, [reviewed.interface_path]);
    assert_eq!(backend.sample_count, samples);
}

#[test]
fn stable_uses_one_exact_interface_handle() {
    fixture(Scenario::Stable, true, 1);
}

#[test]
fn remapped_alias_or_missing_handle_watch_never_samples() {
    fixture(Scenario::AliasRemapped, false, 0);
    fixture(Scenario::HandleWatchDenied, false, 0);
}

#[test]
fn same_metadata_replug_or_handle_loss_never_succeeds() {
    fixture(Scenario::ReplugDuringOpen, false, 0);
    fixture(Scenario::ReplugDuringSample, false, 1);
    fixture(Scenario::RemovedDuringSample, false, 1);
}
