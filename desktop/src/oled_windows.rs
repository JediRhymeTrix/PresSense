use super::*;
use super::settings_view::{Status, WorkerActivity};
use crate::oled_playback_gate::Interval as PlaybackInterval;
use crate::oled_playback_service::{Slot as PlaybackSlot, Status as PlaybackStatus, Proof as PlaybackProof, ArmOnce};
#[cfg(test)]
use super::settings_view::{screen_controls, screen_row};
use crate::native::{self, Paths};
use std::{
    ffi::CString,
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}
#[derive(Default, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
struct Route {
    rect: Rect,
    monitor: usize,
    sdr: bool,
}
#[repr(C)]
#[derive(Default)]
struct Point {
    x: i32,
    y: i32,
}
#[derive(Default)]
struct Sample {
    pointer: Point,
    focus: Rect,
    tick: u32,
}
impl Rect {
    fn activity(self, s: &Sample) -> Activity {
        Activity {
            pointer: (self.left..self.right).contains(&s.pointer.x)
                && (self.top..self.bottom).contains(&s.pointer.y),
            focus: self.left < s.focus.right
                && self.right > s.focus.left
                && self.top < s.focus.bottom
                && self.bottom > s.focus.top,
        }
    }
}

extern "C" {
    fn ps_oled_claim(worker: bool) -> usize;
    fn ps_oled_release(handle: usize);
    fn ps_oled_desktop() -> bool;
    fn ps_oled_route(id: *const i8, out: *mut Route) -> bool;
    fn ps_oled_sample(cursor: *mut Point, focus: *mut Rect, tick: *mut u32, need: bool) -> bool;
    fn ps_oled_read(id: *const i8, route: *const Route, level: *mut Level) -> bool;
    fn ps_oled_change(
        id: *const i8,
        route: *const Route,
        level: Level,
        value: u32,
        until: u64,
        allowed: unsafe extern "C" fn(*const std::ffi::c_void) -> bool,
        context: *const std::ffi::c_void,
    ) -> bool;
    fn ps_oled_cover(route: *const Route, opacity: u8) -> usize;
    fn ps_oled_show(window: usize, route: *const Route) -> bool;
    fn ps_oled_show_playback(window: usize, route: *const Route, context: *const std::ffi::c_void,
        current: unsafe extern "C" fn(*const std::ffi::c_void) -> bool) -> bool;
    fn ps_oled_raise(window: usize) -> bool;
    fn ps_oled_raise_guarded(window: usize, context: *const std::ffi::c_void,
        current: unsafe extern "C" fn(*const std::ffi::c_void) -> bool) -> bool;
    fn ps_oled_close(window: usize);
    fn ps_oled_foreground(name: *mut u16) -> bool;
    #[cfg(any(debug_assertions, pressense_transient))]
    fn ps_oled_foreground_scoped(hwnd: usize, pid: u32, process: *mut std::ffi::c_void, name: *mut u16) -> bool;
    fn ps_oled_apps(
        data: *mut std::ffi::c_void,
        callback: unsafe extern "C" fn(*mut std::ffi::c_void, *const u16, usize),
    ) -> bool;
}

fn active() -> bool {
    !cfg!(test) && unsafe { ps_oled_desktop() }
}
// Driver calls can outlive their caller. Never park the thread that owns a cover
// in a topology or brightness API. A single worker retains the read gate until
// the native call actually finishes. Requests that expired in the queue are inert.
fn driver<T: Send + 'static>(read: impl FnOnce() -> Option<T> + Send + 'static) -> Option<T> {
    type Job = Box<dyn FnOnce() + Send>;
    static JOBS: std::sync::OnceLock<mpsc::SyncSender<Job>> = std::sync::OnceLock::new();
    let queue = JOBS.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<Job>(1);
        std::thread::spawn(move || {
            for job in rx {
                job();
            }
        });
        tx
    });
    // Only one call may be outstanding, including across a worker restart.
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    use std::sync::atomic::Ordering;
    struct Reservation;
    impl Drop for Reservation {
        fn drop(&mut self) {
            BUSY.store(false, Ordering::Release);
        }
    }
    if BUSY.swap(true, Ordering::AcqRel) {
        return None;
    }
    let permit = Reservation;
    let until = Instant::now() + Duration::from_millis(500);
    let (tx, rx) = mpsc::sync_channel(1);
    queue
        .try_send(Box::new(move || {
            let result = {
                let _permit = permit;
                let Ok(_gate) = crate::owner::DISPLAY_READ.try_lock() else {
                    return;
                };
                if Instant::now() >= until {
                    return;
                }
                read()
            };
            let _ = tx.send(result);
        }))
        .ok()?;
    rx.recv_timeout(until.saturating_duration_since(Instant::now()))
        .ok()
        .flatten()
}

fn route(id: &str) -> Option<Route> {
    let id = CString::new(id).ok()?;
    driver(move || {
        let mut r = Route::default();
        (active() && unsafe { ps_oled_route(id.as_ptr(), &mut r) }).then_some(r)
    })
}
fn sample(need: bool) -> Option<Sample> {
    let mut s = Sample::default();
    (active() && unsafe { ps_oled_sample(&mut s.pointer, &mut s.focus, &mut s.tick, need) })
        .then_some(s)
}
fn cover(id: &str, r: &Route, opacity: u8, permit: &Permit) -> usize {
    if route(id).as_ref() != Some(r) {
        return 0;
    }
    let window = unsafe { ps_oled_cover(r, opacity) };
    let show = || unsafe {
        if permit.visibility_sensitive() {
            ps_oled_show_playback(window, r, std::ptr::from_ref(permit).cast(), visibility_current)
        } else {
            ps_oled_show(window, r)
        }
    };
    if window != 0 && (route(id).as_ref() != Some(r) || !permit.fresh() || !show())
    {
        unsafe { ps_oled_close(window) };
        return 0;
    }
    window
}
// Called synchronously from the owned visibility operation. The scoped app
// branch resamples existing app identity only; it never calls WinRT, opens a
// device or pumps the worker message queue.
unsafe extern "C" fn visibility_current(context: *const std::ffi::c_void) -> bool {
    (unsafe { context.cast::<Permit>().as_ref() }).is_some_and(|permit| {
        !permit.stopped.load(std::sync::atomic::Ordering::Acquire)
            && (!permit.app_playback_sensitive() || permit.current_app_policy())
            && permit.playback.as_ref().is_none_or(PlaybackProof::current)
            && !permit.stopped.load(std::sync::atomic::Ordering::Acquire)
    })
}

fn read(claim: &Arc<Claim>, id: &str, r: &Route) -> Option<Level> {
    let id = CString::new(id).ok()?;
    let r = *r;
    let owner = claim.clone();
    driver(move || {
        let _owner = owner;
        let mut l = Level {
            low: 0,
            value: 0,
            high: 0,
        };
        (active() && unsafe { ps_oled_read(id.as_ptr(), &r, &mut l) }).then_some(l)
    })
}
fn write(
    claim: &Arc<Claim>,
    id: &str,
    r: &Route,
    expected: Level,
    value: u32,
    permit: Option<Permit>,
) -> bool {
    // Invoked synchronously on the driver worker immediately before the physical write.
    unsafe extern "C" fn allowed(data: *const std::ffi::c_void) -> bool {
        let permit = unsafe { &*data.cast::<Option<Permit>>() };
        permit.as_ref().is_none_or(Permit::fresh)
    }
    let Ok(id) = CString::new(id) else {
        return false;
    };
    let r = *r;
    extern "system" {
        fn GetTickCount64() -> u64;
    }
    let until = unsafe { GetTickCount64() }.saturating_add(400);
    let owner = claim.clone();
    driver(move || {
        let _owner = owner;
        Some(
            active()
                && unsafe {
                    ps_oled_change(
                        id.as_ptr(),
                        &r,
                        expected,
                        value,
                        until,
                        allowed,
                        std::ptr::addr_of!(permit).cast(),
                    )
                },
        )
    })
    .unwrap_or(false)
}
fn foreground() -> Option<String> {
    let mut name = [0u16; 260];
    if !active() || !unsafe { ps_oled_foreground(name.as_mut_ptr()) } {
        return None;
    }
    let end = name.iter().position(|c| *c == 0)?;
    Some(String::from_utf16(&name[..end]).ok()?.to_lowercase())
}
fn apps() -> Option<BTreeSet<String>> {
    unsafe extern "C" fn receive(names: *mut std::ffi::c_void, ptr: *const u16, len: usize) {
        if let Ok(exe) = String::from_utf16(std::slice::from_raw_parts(ptr, len)) {
            if let Some(name) = app_name(&exe) {
                (*names.cast::<BTreeSet<String>>()).insert(name);
            }
        }
    }
    let mut names = BTreeSet::new();
    (active() && unsafe { ps_oled_apps(std::ptr::addr_of_mut!(names).cast(), receive) })
        .then_some(names)
}

#[cfg(any(debug_assertions, pressense_transient))]
pub(crate) fn scoped_running_apps() -> Option<std::collections::BTreeSet<String>> {
    apps()
}

#[cfg(any(debug_assertions, pressense_transient))]
pub(crate) fn scoped_foreground_app(target: &crate::view_oled_rules::ForegroundTarget) -> Option<String> {
    use std::os::windows::io::AsRawHandle;
    let mut name = [0u16; 260];
    if !active() || !unsafe { ps_oled_foreground_scoped(target.window, target.pid, target.process.as_raw_handle(), name.as_mut_ptr()) } { return None; }
    let end = name.iter().position(|unit| *unit == 0)?;
    app_name(&String::from_utf16(&name[..end]).ok()?)
}


struct Cover(usize);
impl Drop for Cover {
    fn drop(&mut self) {
        unsafe { ps_oled_close(self.0) }
    }
}

struct Claim(usize);
impl Claim {
    fn take(worker: bool) -> Option<Self> {
        let handle = unsafe { ps_oled_claim(worker) };
        (handle != 0).then(|| Self(handle))
    }
}
impl Drop for Claim {
    fn drop(&mut self) {
        unsafe { ps_oled_release(self.0) }
    }
}

type Ledger = BTreeMap<String, Held>;
struct Recovery {
    path: PathBuf,
    held: Ledger,
}
impl Recovery {
    fn open(root: &Path) -> Option<Self> {
        let path = root.join("oled-recovery.json");
        let held = match native::read(&path, 32768).ok()? {
            Some(b) => serde_json::from_slice::<Ledger>(&b).ok()?,
            None => Ledger::new(),
        };
        (held.len() <= 16).then_some(Self { path, held })
    }
    #[cfg(any(debug_assertions, pressense_transient))]
    fn pin_empty_scoped(root: &Path) -> Result<crate::pinned_settings_file::PinnedLocalFile, String> {
        use crate::pinned_settings_file::{LeafMode, PinnedLocalFile};
        let mut pinned = PinnedLocalFile::open(root, std::ffi::OsStr::new("oled-recovery.json"), LeafMode::ReadOnly)?;
        pinned.pin_leaf()?;
        pinned.verify_unchanged()?;
        if let Some(raw) = pinned.read()? {
            let held: Ledger = serde_json::from_slice(&raw).map_err(|_| "Check the brightness recovery file.")?;
            if !held.is_empty() { return Err("Finish brightness restoration before turning on OLED protection.".into()); }
        }
        Ok(pinned)
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    fn open_empty_scoped(root: &Path) -> Result<Self, String> {
        Ok(Self { path: Self::pin_empty_scoped(root)?.path().to_owned(), held: Ledger::new() })
    }

    fn save(&self) -> bool {
        serde_json::to_vec(&self.held)
            .is_ok_and(|data| native::save_file(&self.path, &data).is_ok())
    }
    fn dim(
        &mut self,
        claim: &Arc<Claim>,
        id: &str,
        r: &Route,
        percent: u8,
        permit: &Permit,
    ) -> bool {
        if self.held.contains_key(id) || self.held.len() >= 16 {
            return false;
        }
        if !r.sdr {
            return false;
        }
        let Some(before) = read(claim, id, r) else {
            return false;
        };
        let Some(next) = Held::new(before, percent) else {
            return true;
        };
        self.held.insert(id.into(), next);
        if !self.save() {
            self.held.remove(id);
            return false;
        }
        write(claim, id, r, before, next.target, Some(permit.clone()))
    }
    fn restore(&mut self, claim: Option<&Arc<Claim>>, id: &str) {
        let Some(claim) = claim else { return };
        let Some(&held) = self.held.get(id) else {
            return;
        };
        let Some(r) = route(id) else { return };
        if !r.sdr {
            return;
        }
        let Some(current) = read(claim, id, &r) else {
            return;
        };
        match held.restore(current) {
            Restore::Hold => return,
            Restore::Set(value) if !write(claim, id, &r, current, value, None) => return,
            _ => {}
        }
        self.held.remove(id);
        if !self.save() {
            self.held.insert(id.into(), held);
        }
    }
}


struct Applied {
    cover: Option<Cover>,
    next_raise: u64,
    fallback: bool,
    failed: bool,
}
impl Applied {
    fn retry_due(&self, now: u64) -> bool {
        self.failed && self.cover.is_none() && now >= self.next_raise
    }
    // Windows can reorder visible covers. Follow OLED Sleeper's one-second cadence
    // only while the existing idle and session checks still want this cover.
    fn maintain(&mut self, now: u64, raise: impl FnOnce(usize) -> bool) -> bool {
        if let Some(cover) = &self.cover {
            if now >= self.next_raise {
                self.next_raise = now + 1000;
                self.failed = !raise(cover.0);
                return !self.failed;
            }
        }
        true
    }
}

#[derive(Clone)]
struct Permit {
    policy: Option<Arc<Settings>>,
    hits: u32,
    stopped: Arc<std::sync::atomic::AtomicBool>,
    screen: Screen,
    route: Route,
    tick: u32,
    playback: Option<PlaybackProof>,
    playback_choice: Option<super::PlaybackChoice>,
}
impl Permit {
    fn valid(&self, current: Option<Sample>) -> bool {
        current.is_some_and(|v| {
            !self
                .route
                .rect
                .activity(&v)
                .matches(&self.screen, v.tick != self.tick)
        }) && !self.stopped.load(std::sync::atomic::Ordering::Acquire)
            && self.playback.as_ref().is_none_or(PlaybackProof::current)
    }
    fn matches_policy(&self, front: Option<&str>, running: Option<&BTreeSet<String>>) -> bool {
        self.policy.as_ref().is_none_or(|p| {
            p.matches(front, running).is_ok_and(|bits| {
                if bits == self.hits { return true; }
                if self.playback_choice.is_some_and(|expected| p.playback_choice(bits) != expected) {
                    return false;
                }
                p.effective(bits).screens.iter().any(|s| s == &self.screen)
            })
        })
    }
    fn app_playback_sensitive(&self) -> bool {
        self.playback_choice.is_some() && self.policy.as_ref().is_some_and(|p|
            p.apps.iter().any(|r| !r.playback.is_inherit()))
    }

    fn visibility_sensitive(&self) -> bool {
        self.playback.is_some() || self.app_playback_sensitive()
    }

    fn current_app_policy(&self) -> bool {
        self.policy.as_ref().is_none_or(|policy| {
            let running = policy.apps.iter().any(|r| !r.foreground).then(apps).flatten();
            let front = policy.apps.iter().any(|r| r.foreground).then(foreground).flatten();
            self.matches_policy(front.as_deref(), running.as_ref())
        })
    }

    fn fresh(&self) -> bool {
        !self.stopped.load(std::sync::atomic::Ordering::Acquire) && self.current_app_policy()
            && self.valid(sample(self.screen.focus))
    }
}

struct Engine {
    stopped: Arc<std::sync::atomic::AtomicBool>,
    verified_at: u64,
    running: Option<BTreeSet<String>>,
    next_apps: u64,
    idle: Idle,
    routes: BTreeMap<String, Route>,
    applied: BTreeMap<String, Applied>,
    recovery: Recovery,
    claim: Option<Arc<Claim>>,
    playback: PlaybackSlot,
    playback_scope: u64,
    playback_armed: bool,
    playback_admission: ArmOnce,
    playback_epoch: PlaybackInterval,
}
impl Engine {
    fn invalidate(&mut self, id: &str) {
        self.routes.remove(id);
        self.idle.last.remove(id);
        self.applied.remove(id);
        self.recovery.restore(self.claim.as_ref(), id);
    }
    fn replace_routes(&mut self, routes: BTreeMap<String, Route>) {
        if routes != self.routes {
            for (id, old) in &self.routes {
                if routes.get(id) != Some(old) {
                    self.idle.last.remove(id);
                    self.applied.remove(id);
                    self.recovery.restore(self.claim.as_ref(), id);
                }
            }
            self.routes = routes;
        }
    }
    fn stop_playback(&mut self) {
        if self.playback_armed {
            self.playback.disarm();
            self.playback_armed = false;
            self.playback_admission.reset();
            self.playback_epoch.reset();
        }
    }
    fn clear(&mut self) {
        self.stop_playback();
        self.idle = Idle::default();
        self.routes.clear();
        let ids = std::mem::take(&mut self.applied)
            .into_keys()
            .collect::<Vec<_>>();
        for id in ids {
            self.recovery.restore(self.claim.as_ref(), &id)
        }
        self.claim = None;
    }
    fn restore_pending(&mut self) {
        let ids = self
            .recovery
            .held
            .keys()
            .filter(|id| !self.applied.contains_key(*id))
            .cloned()
            .collect::<Vec<_>>();
        if ids.is_empty() {
            return;
        }
        let Some(claim) = self
            .claim
            .clone()
            .or_else(|| Claim::take(false).map(Arc::new))
        else {
            return;
        };
        for id in ids {
            self.recovery.restore(Some(&claim), &id)
        }
    }
    fn run(
        &mut self,
        settings: &Settings,
        now: u64,
        state: &mut Status,
        refresh: bool,
        cache: &mut Option<(u32, Settings)>,
    ) {
        if refresh {
            self.restore_pending()
        }
        if !settings.armed() {
            self.stop_playback();
            return;
        }
        let follow = settings.mode == Mode::Follow;
        if !active() {
            self.clear();
            state.activity = WorkerActivity::DesktopWait;
            state.pause_reason = Some("Paused. Waiting for the local desktop.");
            return;
        }
        let active = if follow && (refresh || settings.apps.iter().any(|r| r.foreground)) {
            foreground()
        } else {
            None
        };
        if let Some(name) = active.as_deref().and_then(app_name) {
            state.recent = Some(name)
        }
        if follow && settings.apps.iter().any(|r| !r.foreground) && now >= self.next_apps {
            self.running = apps().map(|mut names| {
                names.retain(|n| settings.apps.iter().any(|r| r.exe == *n));
                names
            });
            self.next_apps = now + 500;
        }
        let hits = match settings.matches(active.as_deref(), self.running.as_ref()) {
            Ok(bits) => bits,
            Err(reason) => {
                self.clear();
                state.activity = if reason.rule.is_some() { WorkerActivity::AppPause } else { WorkerActivity::AppWait };
                state.pause_reason = Some(reason.reason);
                state.paused_by = reason.rule;
                return;
            }
        };
        let rules_changed = cache.as_ref().is_none_or(|(bits, _)| *bits != hits);
        if rules_changed {
            let next = settings.effective(hits);
            if let Some((old_hits, prev)) = cache.as_ref() {
                self.idle.reset_changed(prev, &next);
                if settings.playback_choice(*old_hits) != settings.playback_choice(hits) {
                    self.idle.reset_playback(&next);
                }
            }
            *cache = Some((hits, next));
        }
        let baseline = settings;
        let settings = &cache.as_ref().unwrap().1;
        let need = settings.screens.iter().any(|s| s.enabled && s.focus);
        let Some(input) = sample(need) else {
            self.clear();
            state.activity = WorkerActivity::DesktopWait;
            state.pause_reason = Some("Paused. Waiting for the local desktop.");
            return;
        };
        let changed =
            rules_changed || refresh || (self.routes.is_empty() && self.idle.sample.is_none());
        // A short concurrent discovery is not evidence that a display vanished.
        // Allow one refresh interval of grace, then fail closed.
        let busy = crate::owner::DISPLAY_READ.try_lock().is_err();
        if changed && (!busy || rules_changed || now.saturating_sub(self.verified_at) >= 4000) {
            if !busy {
                self.verified_at = now;
            }
            let routes: BTreeMap<_, _> = settings
                .screens
                .iter()
                .filter(|s| s.enabled)
                .filter_map(|s| {
                    route(&s.id)
                        .filter(|r| r.sdr || s.software_only())
                        .map(|r| (s.id.clone(), r))
                })
                .collect();
            self.replace_routes(routes);
        }
        state.unavailable =
            settings.screens.iter().filter(|s| s.enabled).count() - self.routes.len();
        let screens = self
            .routes
            .iter()
            .map(|(id, r)| (id.clone(), r.rect.activity(&input)))
            .collect();
        let media_armed = settings.playback_only && settings.screens.iter()
            .any(|s| s.enabled && s.software_only() && self.routes.contains_key(&s.id));
        if media_armed && !self.playback_armed {
            if let Some(scope) = self.playback_scope.checked_add(1) {
                self.playback_scope = scope;
                self.playback_armed = true;
            }
        } else if !media_armed { self.stop_playback(); }
        let proof = if media_armed && self.playback_armed {
            // Pending means only a retained old worker lease, not permission
            // to start another provider. Admission after confirmed retirement
            // occurs on this same preexisting OLED cadence, not on a new poller.
            self.playback_admission.step(|| self.playback.arm_native(self.playback_scope, Instant::now()));
            let (version, status) = self.playback.observe(self.playback_scope, Instant::now());
            state.playback_unavailable = status == PlaybackStatus::Unavailable;
            if status != PlaybackStatus::Playing {
                self.playback_epoch.reset();
                None
            } else {
                self.playback_epoch.update(Some(version), now);
                self.playback.proof(self.playback_scope, Instant::now(), version)
            }
        } else { None };
        let mut desired = self.idle.step(settings, now, input.tick, &screens);
        if settings.playback_only {
            desired.retain(|&i| {
                let s = &settings.screens[i];
                if !s.software_only() { return true; }
                proof.as_ref().is_some_and(PlaybackProof::current)
                    && self.playback_epoch.eligible(now, u64::from(s.seconds) * 1000)
            });
        }
        let keep: Vec<_> = desired.iter().map(|&i| &settings.screens[i].id).collect();
        let remove: Vec<_> = self
            .applied
            .keys()
            .filter(|id| !keep.contains(id))
            .cloned()
            .collect();
        for id in &remove {
            self.applied.remove(id);
        }
        for id in remove {
            self.recovery.restore(self.claim.as_ref(), &id);
        }
        if desired.is_empty() {
            self.claim = None
        } else if self.claim.is_none() {
            self.claim = Claim::take(false).map(Arc::new);
            if self.claim.is_none() {
                state.activity = WorkerActivity::DisplayWait;
                state.pause_reason = Some("Paused while another display action is active.");
                self.idle = Idle::default();
                return;
            }
        }
        for i in desired {
            if self.stopped.load(std::sync::atomic::Ordering::Acquire) {
                self.clear();
                return;
            }
            let s = &settings.screens[i];
            let retry = self.applied.get(&s.id).is_some_and(|a| a.retry_due(now));
            if self.applied.get(&s.id).is_some_and(|a| !retry && (a.cover.is_none() || now < a.next_raise)) {
                continue;
            }
            let r = &self.routes[&s.id];
            if route(&s.id).as_ref() != Some(r) {
                self.invalidate(&s.id);
                state.unavailable += 1;
                continue;
            }
            let permit = Permit {
                policy: (follow && !baseline.apps.is_empty()).then(|| Arc::new(baseline.clone())),
                hits,
                stopped: self.stopped.clone(),
                screen: s.clone(),
                route: *r,
                tick: input.tick,
                playback_choice: s.software_only().then(|| baseline.playback_choice(hits)),
                playback: if settings.playback_only && s.software_only() {
                    let Some(positive) = proof.as_ref().filter(|p| p.current()).cloned() else {
                        self.invalidate(&s.id);
                        continue;
                    };
                    Some(positive)
                } else { None },
            };
            let retry = if let Some(applied) = self.applied.get_mut(&s.id) {
                if !retry {
                    let sensitive = permit.visibility_sensitive();
                    let kept = permit.fresh() && (applied.maintain(now, |window| unsafe {
                        if sensitive {
                            ps_oled_raise_guarded(window, std::ptr::from_ref(&permit).cast(), visibility_current)
                        } else {
                            ps_oled_raise(window)
                        }
                    }) || !sensitive);
                    if !kept {
                        self.applied.remove(&s.id);
                        self.idle.last.insert(s.id.clone(), now);
                        self.recovery.restore(self.claim.as_ref(), &s.id);
                    }
                    continue;
                }
                Some(applied.fallback)
            } else {
                None
            };
            let fallback = retry.unwrap_or_else(|| {
                s.brightness.is_some_and(|percent| {
                    !self.recovery.dim(
                        self.claim.as_ref().expect("active display claim"),
                        &s.id,
                        r,
                        percent,
                        &permit,
                    )
                })
            });
            let Some(current) = sample(need) else {
                self.recovery.restore(self.claim.as_ref(), &s.id);
                self.clear();
                break;
            };
            if !permit.valid(Some(current)) {
                self.recovery.restore(self.claim.as_ref(), &s.id);
                self.applied.remove(&s.id);
                self.idle.last.insert(s.id.clone(), now);
                continue;
            }
            let opacity = if s.blackout {
                255
            } else if fallback {
                (100 - u32::from(s.brightness.unwrap_or(15))) * 255 / 100
            } else {
                0
            };
            let cover = if opacity > 0 {
                Some(cover(&s.id, r, opacity as u8, &permit))
                    .filter(|h| *h != 0)
                    .map(Cover)
            } else {
                None
            };
            self.applied.insert(
                s.id.clone(),
                Applied {
                    failed: opacity > 0 && cover.is_none(),
                    cover,
                    next_raise: now + 1000,
                    fallback,
                },
            );
        }
        state.activity = WorkerActivity::Idle;
        state.covered = self.applied.values().filter(|a| !a.failed).count();
        state.fallback = self
            .applied
            .values()
            .filter(|a| a.fallback && !a.failed)
            .count();
        state.cover_failures = self.applied.values().filter(|a| a.failed).count();
        state.unavailable += state.cover_failures;
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        self.clear();
    }
}

struct Worker {
    stopped: Arc<std::sync::atomic::AtomicBool>,
    stop: mpsc::Sender<()>,
    thread: Option<std::thread::JoinHandle<()>>,
    status: Arc<Mutex<Status>>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stopped
            .store(true, std::sync::atomic::Ordering::Release);
        let _ = self.stop.send(());
    }
}

fn recovery_status(held: usize) -> Status {
    Status { pending: held, ..Status::default() }
}

struct WorkerAdmission {
    lock: std::fs::File,
    owner: Claim,
    recovery: Recovery,
    #[cfg(any(debug_assertions, pressense_transient))]
    recovery_pin: Option<crate::pinned_settings_file::PinnedLocalFile>,
}

fn reserve_worker(root: &Path, strict_empty_ledger: bool) -> Result<WorkerAdmission, String> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    let mut lock_options = std::fs::OpenOptions::new();
    lock_options.create(true).write(true).truncate(false).share_mode(0);
    if strict_empty_ledger { lock_options.custom_flags(0x0020_0000); }
    let lock = lock_options.open(root.join(".oled-owner.lock"))
        .map_err(|_| "Another window owns OLED protection or the profile is read-only.")?;
    if strict_empty_ledger {
        let metadata = lock.metadata().map_err(|_| "Could not verify the OLED owner lock.")?;
        if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 {
            return Err("OLED protection requires a local regular owner lock.".into());
        }
    }
    let owner = Claim::take(true)
        .ok_or("OLED protection is busy in another window. Use one PresSense profile at a time.")?;
    #[cfg(any(debug_assertions, pressense_transient))]
    let recovery_pin = strict_empty_ledger.then(|| Recovery::pin_empty_scoped(root)).transpose()?;
    #[cfg(any(debug_assertions, pressense_transient))]
    let recovery = if let Some(pin) = &recovery_pin {
        Recovery { path: pin.path().to_owned(), held: Ledger::new() }
    } else { Recovery::open(root).ok_or("Check the saved brightness recovery file.")? };
    #[cfg(not(any(debug_assertions, pressense_transient)))]
    let recovery = Recovery::open(root).ok_or("Check the saved brightness recovery file.")?;
    Ok(WorkerAdmission { lock, owner, recovery,
        #[cfg(any(debug_assertions, pressense_transient))]
        recovery_pin,
    })
}

fn start(root: PathBuf, settings: Settings, ctx: eframe::egui::Context) -> Result<Worker, String> {
    launch_worker(reserve_worker(&root, false)?, settings, ctx, None)
}

fn launch_worker(admission: WorkerAdmission, settings: Settings, ctx: eframe::egui::Context,
    activation: Option<mpsc::Receiver<()>>) -> Result<Worker, String>
{
    let WorkerAdmission { lock, owner, recovery,
        #[cfg(any(debug_assertions, pressense_transient))]
        recovery_pin,
    } = admission;
    #[cfg(any(debug_assertions, pressense_transient))]
    drop(recovery_pin);
    let (stop, rx) = mpsc::channel();
    let initial = recovery_status(recovery.held.len());
    let status = Arc::new(Mutex::new(initial.clone()));
    let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancel = stopped.clone();
    let shared = status.clone();
    let thread = std::thread::Builder::new()
        .name("OLED displays".into())
        .spawn(move || {
            let _lock = (lock, owner);
            if activation.is_some_and(|gate| gate.recv().is_err()) {
                ctx.request_repaint();
                return;
            }
            let mut engine = Engine {
                stopped: cancel,
                verified_at: 0,
                running: None,
                next_apps: 0,
                idle: Idle::default(),
                routes: Default::default(),
                applied: Default::default(),
                recovery,
                claim: None,
                playback: Default::default(),
                playback_scope: 0,
                playback_armed: false,
                playback_admission: Default::default(),
                playback_epoch: Default::default(),
            };
            let start = Instant::now();
            let mut cache = None;
            let mut next_route = 0;
            let mut status = initial;
            loop {
                let now = start.elapsed().as_millis() as u64;
                let refresh = now >= next_route;
                if refresh {
                    next_route = now + 2000;
                }
                let mut next = Status {
                    recent: status.recent.take(),
                    ..Default::default()
                };
                engine.run(&settings, now, &mut next, refresh, &mut cache);
                next.pending = engine
                    .recovery
                    .held
                    .keys()
                    .filter(|id| !engine.applied.contains_key(*id))
                    .count();
                let changed = (
                    status.activity,
                    status.playback_unavailable,
                    status.covered,
                    status.fallback,
                    status.unavailable,
                    status.cover_failures,
                    status.pause_reason,
                    status.paused_by,
                    status.pending,
                ) != (
                    next.activity,
                    next.playback_unavailable,
                    next.covered,
                    next.fallback,
                    next.unavailable,
                    next.cover_failures,
                    next.pause_reason,
                    next.paused_by,
                    next.pending,
                );
                status = next;
                *shared.lock().unwrap() = status.clone();
                if changed {
                    ctx.request_repaint()
                }
                if !settings.armed() && status.pending == 0 {
                    ctx.request_repaint();
                    break;
                }
                let delay = if !settings.armed() {
                    5000
                } else if status.pause_reason.is_some() {
                    500
                } else if engine.applied.is_empty() {
                    250
                } else {
                    50
                };
                if !matches!(
                    rx.recv_timeout(Duration::from_millis(delay)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    break;
                }
            }
        })
        .map_err(|_| "Cannot start OLED protection.")?;
    Ok(Worker {
        stopped,
        stop,
        thread: Some(thread),
        status,
    })
}

#[derive(Default)]
pub struct Controller {
    pub focus: bool,
    pending: usize,
    suspended: bool,
    pub settings: Settings,
    pub error: String,
    scoped_start_deferred: bool,
    available: bool,
    worker: Option<Worker>,
    worker_context: eframe::egui::Context,
    draining: Option<std::thread::JoinHandle<()>>,
    choices: Vec<String>,
    filter: String,
}
// Inert transfer object for a future owner-authorized disable command.
// Hardware and recovery are deliberately not accessible on this worker.
#[cfg(any(debug_assertions, pressense_transient))]
pub(crate) struct StagedProtectionSettings {
    // Field drop order: discard the temporary file before releasing the
    // directory pins and the cooperating writer lock on a denied request.
    replacement: Option<native::StagedFile>,
    pinned: crate::pinned_settings_file::PinnedLocalFile,
    next: Settings,
    _writer: native::ProfileWriter,
}

#[cfg(any(debug_assertions, pressense_transient))]
impl StagedProtectionSettings {
    pub(crate) fn prepare(paths: &Paths, saved: &Settings) -> Result<Self, String> {
        Self::stage(paths, saved, |current| {
            let mut next = current.clone();
            if current.armed() { next.toggle(false); }
            Ok(next)
        })
    }

    fn prepare_enable(paths: &Paths, saved: &Settings, allow_brightness: bool) -> Result<Self, String> {
        Self::stage(paths, saved, |current| crate::view_oled_rules::enable_plan(current, allow_brightness).map(|plan| plan.next))
    }

    #[cfg(test)]
    pub(crate) fn prepare_rule(paths: &Paths, saved: &Settings, edit: crate::view_oled_rules::Edit)
        -> Result<Self, String>
    {
        Self::prepare_rule_change(paths, saved, crate::view_oled_rules::RuleChange::Edit(edit))
    }

    pub(crate) fn prepare_rule_change(paths: &Paths, saved: &Settings, change: crate::view_oled_rules::RuleChange)
        -> Result<Self, String>
    {
        Self::stage(paths, saved, |current| change.apply(current))
    }

    pub(crate) fn prepare_playback_only(paths: &Paths, saved: &Settings, enabled: bool)
        -> Result<Self, String>
    {
        Self::stage(paths, saved, |current| {
            if current.armed() { return Err("Turn protection off before changing playback gating.".into()); }
            let mut next = current.clone();
            next.playback_only = enabled;
            Ok(next)
        })
    }

    pub(crate) fn prepare_screen_change(paths: &Paths, saved: &Settings,
        change: crate::view_oled_rules::ScreenChange) -> Result<Self, String>
    {
        Self::stage(paths, saved, |current| change.apply(current))
    }

    fn stage(paths: &Paths, saved: &Settings, edit: impl FnOnce(&Settings) -> Result<Settings, String>)
        -> Result<Self, String>
    {
        let mut pinned = crate::pinned_settings_file::PinnedLocalFile::open(
            &paths.root, std::ffi::OsStr::new("oled.json"), crate::pinned_settings_file::LeafMode::Replace)?;
        let scoped = Paths::new(paths.agent.clone(), pinned.root().to_owned(), paths.portable);
        let writer = native::profile_writer_existing_plain(&scoped)?;
        pinned.pin_leaf()?;
        let raw = pinned.read()?;
        let current = raw.as_deref().map_or_else(|| Ok(Settings::default()), |raw| {
            serde_json::from_slice(raw).map_err(|_| "Check oled.json before editing OLED protection.")
        })?;
        if &current != saved { return Err("OLED settings changed. Reopen PresSense and try again.".into()); }
        if raw.as_ref().is_some_and(|raw| {
            serde_json::from_slice::<serde_json::Value>(raw).ok().is_none_or(|document| {
                !document.get("mode").is_some_and(serde_json::Value::is_string)
                    || document.get("apps").and_then(serde_json::Value::as_array).is_some_and(|rules| {
                        rules.iter().any(|rule| rule.get("pause").is_some()
                            || !rule.get("action").is_some_and(serde_json::Value::is_string))
                    })
            })
        }) {
            return Err("Use standard Settings to preserve the legacy OLED configuration before changing it.".into());
        }
        let next = edit(&current)?;
        let replacement = if next == current {
            None
        } else {
            next.validate()?;
            let bytes = serde_json::to_vec_pretty(&next).map_err(|_| "Cannot encode OLED settings.")?;
            if bytes.len() > 65536 { return Err("Too many display or app rules.".into()); }
            Some(native::stage_file(pinned.path(), &bytes)?)
        };
        Ok(Self { pinned, replacement, next, _writer: writer })
    }

    pub(crate) fn commit(mut self, allowed: impl FnOnce() -> bool) -> Result<Option<Settings>, String> {
        self.commit_in_place(allowed).map(|changed| changed.then_some(self.next))
    }

    fn commit_in_place(&mut self, allowed: impl FnOnce() -> bool) -> Result<bool, String> {
        self.pinned.verify_unchanged()?;
        if !allowed() { return Err("OLED protection not changed. Try again from the focused Settings window.".into()); }
        if let Some(file) = self.replacement.take() {
            // Windows' ordinary atomic replace refuses to replace an open
            // destination. Release only the checked leaf now: container
            // handles and the cooperating owner lock still span the call.
            self.pinned.release_replacement_leaf()?;
            file.commit()?;
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

/// Existence, not contents, prevents unattended activation. Write this
/// before publishing an On policy; remove it only while the owner lock is
/// held and the current foreground/route is still authorized.
const ACTIVATION_PENDING: &str = "oled-activation.pending";

fn activation_pending(root: &Path) -> bool {
    match std::fs::symlink_metadata(root.join(ACTIVATION_PENDING)) {
        Ok(_) => true,
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

fn retire_activation_marker(root: &Path, allowed: impl FnOnce() -> bool) -> Result<(), String> {
    use std::os::windows::fs::MetadataExt;
    let path = root.join(ACTIVATION_PENDING);
    match std::fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() && metadata.file_attributes() & 0x400 == 0 => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return if allowed() { Ok(()) } else { Err("OLED activation scope expired.".into()) };
        }
        _ => return Err("The OLED activation marker could not be verified.".into()),
    }
    if !allowed() { return Err("OLED activation scope expired.".into()); }
    std::fs::remove_file(path).map_err(|_| "Could not clear the OLED activation marker.".into())
}

#[cfg(any(debug_assertions, pressense_transient))]
struct PendingActivation {
    marker: Option<native::StagedFile>,
    pin: crate::pinned_settings_file::PinnedLocalFile,
}

#[cfg(any(debug_assertions, pressense_transient))]
impl PendingActivation {
    fn stage(root: &Path) -> Result<Self, String> {
        use crate::pinned_settings_file::{LeafMode, PinnedLocalFile};
        let mut pin = PinnedLocalFile::open(root, std::ffi::OsStr::new(ACTIVATION_PENDING), LeafMode::Replace)?;
        pin.pin_leaf()?;
        let marker = if pin.read()?.is_some() { None }
            else { Some(native::stage_file(pin.path(), b"PresSense OLED activation pending v1\n")?) };
        Ok(Self { marker, pin })
    }

    fn mark(&mut self, allowed: impl FnOnce() -> bool) -> Result<(), String> {
        self.pin.verify_unchanged()?;
        if !allowed() { return Err("OLED activation scope expired.".into()); }
        if let Some(marker) = self.marker.take() {
            self.pin.release_replacement_leaf()?;
            marker.commit()?;
            self.pin.pin_leaf()?;
        }
        Ok(())
    }

    fn retire(mut self, allowed: impl FnOnce() -> bool) -> Result<(), String> {
        self.pin.verify_unchanged()?;
        if self.pin.read()?.is_none() { return Err("The OLED activation marker is missing.".into()); }
        self.pin.release_replacement_leaf()?;
        retire_activation_marker(self.pin.root(), allowed)
    }
}

#[cfg(any(debug_assertions, pressense_transient))]
fn retire_after_parking<T>(pending: PendingActivation, park: impl FnOnce() -> Result<T, String>,
    allowed: impl FnOnce() -> bool) -> Result<T, (String, Option<T>)>
{
    let parked = park().map_err(|error| (error, None))?;
    match pending.retire(allowed) {
        Ok(()) => Ok(parked),
        Err(error) => Err((error, Some(parked))),
    }
}

#[cfg(any(debug_assertions, pressense_transient))]
pub(crate) struct PreparedProtection {
    pending: PendingActivation,
    file: StagedProtectionSettings,
    admission: WorkerAdmission,
}

#[cfg(any(debug_assertions, pressense_transient))]
pub(crate) struct EnabledProtection {
    pending: PendingActivation,
    file: StagedProtectionSettings,
    admission: WorkerAdmission,
}

#[cfg(any(debug_assertions, pressense_transient))]
impl PreparedProtection {
    pub(crate) fn stage(paths: &Paths, saved: &Settings, allow_brightness: bool) -> Result<Self, String> {
        let file = StagedProtectionSettings::prepare_enable(paths, saved, allow_brightness)?;
        // The unique empty-ledger worker reservation does not start a thread or
        // execute a hardware action. It spans CAS or is dropped on denial.
        let pending = PendingActivation::stage(file.pinned.root())?;
        let admission = reserve_worker(file.pinned.root(), true)?;
        Ok(Self { pending, file, admission })
    }

    pub(crate) fn commit(mut self, mut allowed: impl FnMut() -> bool) -> Result<EnabledProtection, String> {
        let recovery_valid = || self.admission.recovery_pin.as_ref()
            .is_some_and(|pin| pin.verify_unchanged().is_ok());
        self.pending.mark(|| recovery_valid() && allowed())?;
        if !self.file.commit_in_place(|| recovery_valid() && allowed())? {
            return Err("OLED protection changed. Refresh and try again.".into());
        }
        Ok(EnabledProtection { pending: self.pending, file: self.file, admission: self.admission })
    }
}

impl Controller {
    pub fn open(paths: &Paths, ctx: &eframe::egui::Context, live: bool, paused: bool) -> Self {
        let mut this = Self {
            suspended: paused,
            available: live && !cfg!(test),
            worker_context: ctx.clone(),
            ..Default::default()
        };
        if live {
            match Self::load(paths) {
                Ok(s) => {
                    this.settings = s;
                    this.scoped_start_deferred = activation_pending(&paths.root);
                    this.refresh(paths, ctx);
                }
                Err(e) => this.error = e,
            }
        }
        this
    }
    fn load(paths: &Paths) -> Result<Settings, String> {
        let Some(data) = native::read(&paths.root.join("oled.json"), 65536)? else {
            return Ok(Settings::default());
        };
        let s: Settings = serde_json::from_slice(&data)
            .map_err(|_| "Check oled.json before editing OLED protection.")?;
        s.validate()?;
        Ok(s)
    }
    fn preserve_legacy(paths: &Paths) -> Result<(), String> {
        let Some(old) = native::read(&paths.root.join("oled.json"), 65536)? else {
            return Ok(());
        };
        let value: serde_json::Value = serde_json::from_slice(&old)
            .map_err(|_| "Cannot read prior OLED settings.")?;
        if value.get("mode").is_some() || value["apps"].as_array()
            .is_some_and(|rules| rules.iter().any(|rule| rule.get("pause").is_none())) {
            return Ok(());
        }
        let backup = paths.root.join("oled.before-alpha17.json");
        if native::read(&backup, 65536)?.is_none() {
            native::save_file(&backup, &old)?;
        }
        if native::read(&backup, 65536)?.as_ref() != Some(&old) {
            return Err("Back up your current OLED settings and move the older oled.before-alpha17.json aside before retrying.".into());
        }
        Ok(())
    }
    fn request_stop(&mut self) {
        if let Some(mut worker) = self.worker.take() {
            self.draining = worker.thread.take();
        }
    }
    fn refresh(&mut self, paths: &Paths, ctx: &eframe::egui::Context) {
        self.request_stop();
        if self.draining.as_ref().is_some_and(|h| !h.is_finished()) {
            ctx.request_repaint_after(Duration::from_millis(80));
            return;
        }
        self.draining = None;
        if !self.available {
            return;
        }
        let Some(recovery) = Recovery::open(&paths.root) else {
            self.error = "Check the saved brightness recovery file.".into();
            return;
        };
        self.pending = recovery.held.len();
        if self.scoped_start_deferred && self.pending == 0 { return; }
        if (self.settings.armed() || self.pending > 0) && !self.suspended {
            let settings = self.settings.clone();
            let settings = if self.scoped_start_deferred {
                // A delayed/disconnected enable cannot later launch new
                // effects via refresh. Still honor previously owned recovery.
                let mut restore_only = settings;
                restore_only.toggle(false);
                restore_only
            } else { settings };
            match start(paths.root.clone(), settings, self.worker_context.clone()) {
                Ok(w) => self.worker = Some(w),
                Err(e) => self.error = e,
            }
        }
    }
    pub fn update(
        &mut self,
        paths: &Paths,
        ctx: &eframe::egui::Context,
        next: Settings,
    ) -> Result<(), String> {
        if self.settings == next {
            return Ok(());
        }
        next.validate()?;
        let guard = native::profile_writer(paths)?;
        if Self::load(paths)? != self.settings {
            return Err("OLED settings changed in another window. Reopen PresSense.".into());
        }
        let bytes = serde_json::to_vec_pretty(&next).map_err(|_| "Cannot encode OLED settings.")?;
        if bytes.len() > 65536 {
            return Err("Too many display or app rules.".into());
        }
        Self::preserve_legacy(paths)?;
        native::save_file(&paths.root.join("oled.json"), &bytes)?;
        let explicit_rearm = !self.settings.armed() && next.armed();
        let cleanup = if explicit_rearm || !next.armed() {
            retire_activation_marker(&paths.root, || true)
        } else { Ok(()) };
        self.scoped_start_deferred = activation_pending(&paths.root);
        drop(guard);
        self.settings = next;
        self.error = cleanup.as_ref().err().cloned().unwrap_or_default();
        self.refresh(paths, ctx);
        // The requested preferences are already saved. A failed marker
        // retirement is an inactive status, not a rolled-back save.
        Ok(())
    }
    pub fn suspend(&mut self, paths: &Paths, ctx: &eframe::egui::Context, blocked: bool) {
        if self.suspended != blocked
            || self.draining.is_some()
            || self
                .worker
                .as_ref()
                .is_some_and(|w| w.thread.as_ref().is_some_and(|h| h.is_finished()))
        {
            self.suspended = blocked;
            self.refresh(paths, ctx);
        }
    }
    pub fn restoring(&self) -> bool {
        self.draining.is_some()
    }
    pub fn input_barrier(
        &mut self,
        root: PathBuf,
    ) -> impl FnOnce() -> Result<(), String> + Send + 'static {
        let wait = self.draining.take();
        move || {
            if let Some(h) = wait {
                h.join()
                    .map_err(|_| "Check OLED protection before switching inputs.")?;
            }
            if Recovery::open(&root).is_none_or(|r| !r.held.is_empty()) {
                return Err(
                    "Brightness restore pending. Check the connection and brightness controls before switching inputs."
                        .into(),
                );
            }
            Ok(())
        }
    }
    #[cfg(any(debug_assertions, pressense_transient))]
    pub(crate) fn scoped_rules_available(&self) -> bool {
        self.available && !self.settings.armed() && self.worker.is_none()
            && !self.restoring() && self.pending == 0 && self.error.is_empty()
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    pub(crate) fn passive_recovery_clear(root: &Path) -> bool {
        Recovery::open_empty_scoped(root).is_ok()
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    pub(crate) fn scoped_enable_available(&self) -> bool {
        self.scoped_rules_available() && !self.suspended
            && (crate::view_oled_rules::enable_plan(&self.settings, false).is_ok()
                || crate::view_oled_rules::enable_plan(&self.settings, true).is_ok())
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    pub(crate) fn activate_verified_protection(&mut self, enabled: EnabledProtection, allowed: impl FnOnce() -> bool) -> bool {
        debug_assert!(self.scoped_enable_available());
        let EnabledProtection { pending, file, mut admission } = enabled;
        self.settings = file.next.clone();
        self.scoped_start_deferred = true;
        let recovery_pin = admission.recovery_pin.take();
        let parked = retire_after_parking(pending, || {
            let (activate, activation) = mpsc::sync_channel(1);
            let worker = launch_worker(admission, self.settings.clone(), self.worker_context.clone(), Some(activation))?;
            Ok((worker, activate))
        }, || recovery_pin.as_ref().is_some_and(|pin| pin.verify_unchanged().is_ok()) && allowed());
        drop(recovery_pin);
        drop(file);
        match parked {
            Ok((mut worker, activate)) => {
                // No worker work occurs before this one-owner handoff. The
                // authorized marker deletion is the durable linearization point.
                self.scoped_start_deferred = false;
                if activate.try_send(()).is_err() {
                    self.draining = worker.thread.take();
                    self.error = "OLED protection is authorized but the worker exited before activation.".into();
                    return false;
                }
                self.worker = Some(worker);
                self.error.clear();
                true
            }
            Err((error, parked)) => {
                if let Some((mut worker, activate)) = parked {
                    self.draining = worker.thread.take();
                    drop(activate);
                }
                self.error = format!("OLED protection saved but inactive. {error} Switch it off and turn it on again.");
                false
            }
        }
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    pub(crate) fn apply_persisted_rule(&mut self, next: Settings) {
        debug_assert!(self.scoped_rules_available() && !next.armed());
        // This only caches the saved preferences for a subsequent explicit
        // enable. No topology, driver or worker operation is performed.
        self.settings = next;
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    pub(crate) fn scoped_off_available(&self) -> bool {
        self.available && self.settings.armed() && !self.restoring()
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    pub(crate) fn apply_persisted_off(&mut self, next: Settings, paths: &Paths, ctx: &eframe::egui::Context) {
        debug_assert!(!next.armed());
        self.scoped_start_deferred = false;
        self.settings = next;
        self.error.clear();
        // Reuse the existing owner worker/recovery ledger. An Off preference
        // cannot authorize a new per-screen policy or brightness claim.
        self.refresh(paths, ctx);
    }

    pub fn set_enabled(
        &mut self,
        paths: &Paths,
        ctx: &eframe::egui::Context,
        enabled: bool,
    ) -> Result<(), String> {
        let mut next = self.settings.clone();
        next.toggle(enabled);
        self.update(paths, ctx, next)
    }
    fn status(&self) -> Status {
        self.worker
            .as_ref()
            .map(|w| w.status.lock().unwrap().clone())
            .unwrap_or_else(|| Status {
                pending: self.pending,
                ..Default::default()
            })
    }
    #[cfg(any(debug_assertions, pressense_transient))]
    pub(crate) fn view_totals(&self) -> (bool, bool, u8, u8, u8, bool) {
        let screens = self.settings.screens.iter().filter(|screen| screen.enabled).count().min(MAX_SCREENS) as u8;
        let rules = self.settings.apps.len().min(MAX_APPS) as u8;
        let pending = self.worker.as_ref().and_then(|worker|
            worker.status.try_lock().ok().map(|status| status.pending))
            .unwrap_or(self.pending).min(MAX_SCREENS) as u8;
        (self.settings.armed(), self.restoring(), screens, rules, pending, !self.error.is_empty())
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    pub(crate) fn view_activity(&self) -> crate::app::settings_view::ProtectionActivity {
        let running = self.worker.as_ref().and_then(|worker| worker.thread.as_ref())
            .is_some_and(|thread| !thread.is_finished());
        let status = self.worker.as_ref().and_then(|worker| worker.status.try_lock().ok());
        project_activity(self.suspended, running, status.as_deref())
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    pub(crate) fn playback_unavailable(&self) -> bool { self.status().playback_unavailable }

    pub fn summary(&self) -> serde_json::Value {
        let s = self.status();
        serde_json::json!({"enabled":self.settings.armed(),"default_enabled":self.settings.enabled,"mode":self.settings.mode,"restoring":self.restoring(),"monitoring":self.settings.armed() && self.worker.is_some(),"paused":s.pause_reason.is_some() || self.suspended,
        "screens":self.settings.screens.iter().filter(|x|x.enabled).count(),"rules":self.settings.apps.len(),
        "protected":s.covered,"fallback":s.fallback,"unavailable":s.unavailable,"restore_pending":s.pending,
        "settings_error":!self.error.is_empty(),"playback_only":self.settings.playback_only,"playback_unavailable":s.playback_unavailable})
    }
}

#[cfg(any(debug_assertions, pressense_transient))]
fn project_activity(suspended: bool, running: bool, status: Option<&Status>)
    -> crate::app::settings_view::ProtectionActivity
{
    use crate::app::settings_view::ProtectionActivity as Activity;
    if suspended { return Activity::Paused; }
    if !running { return Activity::NotRunning; }
    let Some(status) = status else { return Activity::Checking; };
    if status.cover_failures > 0 {
        return if status.covered > 0 { Activity::PartlyCovered } else { Activity::CoverFailed };
    }
    if status.unavailable > 0 { return Activity::Unavailable; }
    if status.fallback > 0 { return Activity::Fallback; }
    match status.activity {
        WorkerActivity::Checking => Activity::Checking,
        WorkerActivity::DesktopWait => Activity::DesktopWait,
        WorkerActivity::DisplayWait => Activity::DisplayWait,
        WorkerActivity::AppWait => Activity::AppWait,
        WorkerActivity::AppPause => Activity::AppPause,
        WorkerActivity::Idle if status.covered > 0 => Activity::Covering,
        WorkerActivity::Idle => Activity::Idle,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(debug_assertions, pressense_transient))]
    #[test]
    fn passive_input_check_leaves_active_oled_worker_ownership_and_ledger_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let recovery = dir.path().join("oled-recovery.json");
        let ledger = Ledger::from([("fixture-display".into(), Held {
            original: Level { low: 0, value: 85, high: 100 }, target: 20,
        })]);
        let bytes = serde_json::to_vec(&ledger).unwrap();
        std::fs::write(&recovery, &bytes).unwrap();
        let (stop, inbox) = mpsc::channel();
        let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let status = Arc::new(Mutex::new(Status::default()));
        let mut active = Controller::default();
        active.available = true;
        active.settings.mode = crate::oled::Mode::ForceOn;
        active.pending = 1;
        active.worker = Some(Worker { stopped: stopped.clone(), stop, thread: None, status: status.clone() });
        let opened = crate::view_input::run_passive_read(&active, false, eframe::egui::Context::default(),
            || panic!("an active OLED owner must not start the reader"));
        assert!(!opened);
        assert!(!Controller::passive_recovery_clear(dir.path()));
        assert!(!active.suspended && !active.restoring() && active.pending == 1);
        assert!(active.worker.as_ref().is_some_and(|worker| Arc::ptr_eq(&worker.status, &status)));
        assert!(!stopped.load(std::sync::atomic::Ordering::Acquire));
        assert_eq!(inbox.try_recv(), Err(mpsc::TryRecvError::Empty));
        assert_eq!(std::fs::read(recovery).unwrap(), bytes);
        assert!(!dir.path().join(".oled-owner.lock").exists());
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    #[test]
    fn software_worker_reports_pending_app_pause_unavailable_and_actual_coverage_separately() {
        use crate::app::settings_view::ProtectionActivity as Activity;
        let status = Status::default();
        assert_eq!(project_activity(false, false, None), Activity::NotRunning);
        assert_eq!(project_activity(false, true, Some(&status)), Activity::Checking);
        let status = Status { activity: WorkerActivity::AppPause, ..Status::default() };
        assert_eq!(project_activity(false, true, Some(&status)), Activity::AppPause);
        let status = Status { activity: WorkerActivity::AppWait, ..Status::default() };
        assert_eq!(project_activity(false, true, Some(&status)), Activity::AppWait);
        let status = Status { activity: WorkerActivity::Idle, unavailable: 1, ..Status::default() };
        assert_eq!(project_activity(false, true, Some(&status)), Activity::Unavailable);
        let status = Status { activity: WorkerActivity::Idle, covered: 1, ..Status::default() };
        assert_eq!(project_activity(false, true, Some(&status)), Activity::Covering);
        let fallback = Status { fallback: 1, ..status.clone() };
        assert_eq!(project_activity(false, true, Some(&fallback)), Activity::Fallback);
        let failed = Status { activity: WorkerActivity::Idle, covered: 1, cover_failures: 1, unavailable: 1, ..Status::default() };
        assert_eq!(project_activity(false, true, Some(&failed)), Activity::PartlyCovered);
        let failed = Status { covered: 0, ..failed };
        assert_eq!(project_activity(false, true, Some(&failed)), Activity::CoverFailed);

    }

    #[cfg(any(debug_assertions, pressense_transient))]
    #[test]
    fn software_enable_stages_no_live_worker_and_rejects_a_nonempty_ledger() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::new("inert".into(), root.path().into(), true);
        let saved = Settings { screens: vec![crate::oled::Screen::new("synthetic-display".into())], ..Default::default() };
        let original = serde_json::to_vec_pretty(&saved).unwrap();
        let preferences = paths.root.join("oled.json");
        std::fs::write(&preferences, &original).unwrap();
        assert!(Recovery::open_empty_scoped(&paths.root).unwrap().held.is_empty());
        let stage = StagedProtectionSettings::prepare_enable(&paths, &saved, false).unwrap();
        assert!(!paths.root.join(".oled-owner.lock").exists(), "configuration staging never claims a worker");
        assert!(stage.commit(|| false).is_err());
        assert_eq!(std::fs::read(&preferences).unwrap(), original);
        let clean = paths.root.join("oled-recovery.json");
        let pending = Ledger::from([("synthetic-display".into(), Held {
            original: Level { low: 0, value: 85, high: 100 }, target: 20,
        })]);
        let absent_recovery = Recovery::pin_empty_scoped(&paths.root).unwrap();
        std::fs::write(&clean, b"{}").unwrap();
        assert!(absent_recovery.verify_unchanged().is_err());
        drop(absent_recovery);
        std::fs::write(&clean, serde_json::to_vec(&pending).unwrap()).unwrap();
        assert!(Recovery::open_empty_scoped(&paths.root).is_err());
        std::fs::write(&clean, b"invalid storage").unwrap();
        assert!(Recovery::open_empty_scoped(&paths.root).is_err());
        assert_eq!(std::fs::read(&preferences).unwrap(), original);
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    #[test]
    fn oled_park_failure_keeps_the_durable_marker_and_never_checks_activation() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::new("inert".into(), root.path().into(), true);
        let mut marker = PendingActivation::stage(&paths.root).unwrap();
        marker.mark(|| true).unwrap();
        let error = retire_after_parking::<()> (marker, || Err("fixture thread spawn failed".into()), || {
            panic!("launch failure must not retire the marker")
        }).unwrap_err();
        assert_eq!(error, ("fixture thread spawn failed".into(), None));
        assert!(activation_pending(&paths.root));
        let mut armed = Settings { screens: vec![crate::oled::Screen::new("scratch-display".into())], ..Default::default() };
        armed.toggle(true);
        std::fs::write(paths.root.join("oled.json"), serde_json::to_vec_pretty(&armed).unwrap()).unwrap();
        let reopened = Controller::open(&paths, &eframe::egui::Context::default(), true, false);
        assert!(reopened.settings.armed() && reopened.scoped_start_deferred && reopened.worker.is_none());
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    #[test]
    fn oled_activation_pending_survives_denial_and_restart_until_legacy_off_on() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::new("inert".into(), root.path().into(), true);
        let ctx = eframe::egui::Context::default();
        let settings = Settings { screens: vec![crate::oled::Screen::new("scratch-display".into())], ..Default::default() };
        let file = paths.root.join("oled.json");
        std::fs::write(&file, serde_json::to_vec_pretty(&settings).unwrap()).unwrap();

        let mut marker = PendingActivation::stage(&paths.root).unwrap();
        assert!(!activation_pending(&paths.root));
        assert!(marker.mark(|| false).is_err());
        assert!(!activation_pending(&paths.root));
        marker.mark(|| true).unwrap();
        assert!(activation_pending(&paths.root));
        // Crash or failed eligibility after the armed policy reached disk.
        let mut staged = StagedProtectionSettings::prepare_enable(&paths, &settings, false).unwrap();
        assert!(staged.commit_in_place(|| true).unwrap());
        drop(staged);
        assert!(marker.retire(|| false).is_err());
        let mut reopened = Controller::open(&paths, &ctx, true, false);
        assert!(reopened.settings.armed() && reopened.scoped_start_deferred);
        assert!(reopened.worker.is_none());

        // A failed recovery cleanup must never make a fresh open active.
        let marker_file = paths.root.join(ACTIVATION_PENDING);
        std::fs::remove_file(&marker_file).unwrap();
        std::fs::create_dir(&marker_file).unwrap();
        assert!(retire_activation_marker(&paths.root, || true).is_err());
        assert!(Controller::open(&paths, &ctx, true, false).scoped_start_deferred);
        std::fs::remove_dir(marker_file).unwrap();
        PendingActivation::stage(&paths.root).unwrap().mark(|| true).unwrap();

        // Real legacy storage mutation, in a build where device workers
        // are unavailable by construction. Merely reopening didn't rearm.
        reopened.set_enabled(&paths, &ctx, false).unwrap();
        assert!(!reopened.settings.armed() && !activation_pending(&paths.root));
        reopened.set_enabled(&paths, &ctx, true).unwrap();
        assert!(reopened.settings.armed() && !activation_pending(&paths.root));
        assert!(!Controller::open(&paths, &ctx, true, false).scoped_start_deferred);
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    #[test]
    fn foreground_app_rule_cannot_commit_after_the_original_deadline() {
        use crate::view_oled_rules::{CaptureScope, Catalog, RuleChange, SelectApp};
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::new("inert".into(), root.path().into(), true);
        let saved = Settings { mode: Mode::ForceOff, ..Default::default() };
        let original = serde_json::to_vec_pretty(&saved).unwrap();
        std::fs::write(paths.root.join("oled.json"), &original).unwrap();
        let now = Instant::now();
        let mut scope = CaptureScope::begin(1, 2, 3, now).unwrap();
        assert!(scope.capture(1, 4, true, now + Duration::from_secs(1)));
        let expires = scope.deadline();
        assert!(scope.bind_after_refocus(1, 4, 5, expires - Duration::from_millis(1)));
        let catalog = Catalog::new(6, [String::from("fixture.exe")], &saved).unwrap();
        let app = catalog.resolve(SelectApp { listing: 6, slot: 0 }).unwrap();
        let pending = StagedProtectionSettings::prepare_rule_change(&paths, &saved, RuleChange::Add(app)).unwrap();
        let stage_completed = expires + Duration::from_millis(1);
        assert!(pending.commit(|| stage_completed < expires).is_err());
        assert_eq!(std::fs::read(paths.root.join("oled.json")).unwrap(), original);
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    #[test]
    fn inactive_screen_edits_persist_only_after_final_scope_and_never_start_worker() {
        use crate::view_oled_rules::{ScreenChange, ScreenEdit};
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::new("inert".into(), root.path().into(), true);
        let mut owner = Controller::default();
        owner.available = true;
        owner.settings.screens.push(crate::oled::Screen::new("fixture-screen".into()));
        let path = paths.root.join("oled.json");
        let original = serde_json::to_vec_pretty(&owner.settings).unwrap();
        std::fs::write(&path, &original).unwrap();
        let screen = &owner.settings.screens[0];
        let edit = ScreenEdit { row: 0, enabled: screen.enabled, seconds: 123, sources: screen.sources(), method: crate::oled::Method::Dim(32) };
        let stage = StagedProtectionSettings::prepare_screen_change(&paths, &owner.settings, ScreenChange::Edit(edit)).unwrap();
        assert!(stage.commit(|| false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let persisted = StagedProtectionSettings::prepare_screen_change(&paths, &owner.settings, ScreenChange::Edit(edit))
            .unwrap().commit(|| true).unwrap().unwrap();
        owner.apply_persisted_rule(persisted);
        assert_eq!(owner.settings.screens[0].seconds, 123);
        assert_eq!(owner.settings.screens[0].method(), crate::oled::Method::Dim(32));
        assert!(crate::view_oled_rules::software_enable(&owner.settings).is_err());
        let invalid = ScreenEdit { method: crate::oled::Method::Dim(0), ..edit };
        assert!(StagedProtectionSettings::prepare_screen_change(&paths, &owner.settings, ScreenChange::Edit(invalid)).is_err());
        assert_eq!(owner.settings.screens[0].id, "fixture-screen");
        assert!(!owner.settings.armed() && owner.worker.is_none());
        assert!(!paths.root.join("presence.conf").exists());
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    #[test]
    fn oled_app_override_updates_only_the_selected_off_rule_file() {
        use crate::oled::{Method, Overrides, Rule};
        use crate::view_oled_rules::{RuleChange, ScreenOverride};
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::new("inert".into(), root.path().into(), true);
        let mut saved = Settings {
            screens: vec![crate::oled::Screen::new("selected-screen".into()), crate::oled::Screen::new("other-screen".into())],
            ..Default::default()
        };
        saved.apps.push(Rule { exe: "player.exe".into(), foreground: true, action: Action::Inherit, playback: Default::default(),
            overrides: [("other-screen".into(), Overrides { seconds: Some(80), ..Default::default() })].into() });
        let file = paths.root.join("oled.json");
        let original = serde_json::to_vec_pretty(&saved).unwrap();
        std::fs::write(&file, &original).unwrap();
        let value = ScreenOverride { selection: 3, listing: 4, app: 0, screen: 0, values: Overrides { method: Some(Method::Dim(26)), ..Default::default() } };
        let stage = || StagedProtectionSettings::prepare_rule_change(&paths, &saved, RuleChange::Override(value)).unwrap();
        assert!(stage().commit(|| false).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), original);
        let edited = stage().commit(|| true).unwrap().unwrap();
        assert!(!edited.armed());
        assert_eq!(edited.screens, saved.screens);
        assert_eq!(edited.apps[0].overrides.get("other-screen"), saved.apps[0].overrides.get("other-screen"));
        assert_eq!(edited.apps[0].overrides.get("selected-screen"), Some(&value.values));
        assert!(!paths.root.join(".oled-owner.lock").exists());
        assert!(!paths.root.join("oled-recovery.json").exists());
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    #[test]
    fn scoped_rule_updates_saved_off_behavior_without_starting_oled() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::new("inert".into(), root.path().into(), true);
        let mut owner = Controller::default();
        owner.available = true; // Simulated availability. Never invoke refresh/start.
        owner.settings = serde_json::from_str(
            r#"{"mode":"force_off","enabled":true,"apps":[{"exe":"player.exe","foreground":true,"action":"inherit"}]}"#
        ).unwrap();
        owner.settings.screens.push(crate::oled::Screen::new("fixture-screen".into()));
        let path = paths.root.join("oled.json");
        let original = serde_json::to_vec_pretty(&owner.settings).unwrap();
        std::fs::write(&path, &original).unwrap();
        let edit = crate::view_oled_rules::Edit { index: 0, foreground: false, action: Action::Off, playback: None };
        let stage = StagedProtectionSettings::prepare_rule(&paths, &owner.settings, edit).unwrap();
        assert!(stage.commit(|| false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let configured = StagedProtectionSettings::prepare_rule(&paths, &owner.settings, edit).unwrap()
            .commit(|| true).unwrap().unwrap();
        owner.apply_persisted_rule(configured.clone());
        assert!(owner.scoped_rules_available() && !owner.settings.armed() && owner.worker.is_none());
        assert_eq!(configured.apps[0].exe, "player.exe");
        assert!(configured.enabled);
        assert!(StagedProtectionSettings::prepare_rule(&paths, &configured, edit).unwrap().commit(|| true).unwrap().is_none());
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    #[test]
    fn scoped_protection_off_stages_only_the_current_modern_file_and_preserves_rules() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::new("inert".into(), root.path().into(), true);
        let path = root.path().join("oled.json");
        let mut base = Settings::default();
        base.enabled = true;
        base.screens.push(Screen::new("TEST-DISPLAY".into()));
        let original = serde_json::to_vec_pretty(&base).unwrap();
        native::save_file(&path, &original).unwrap();
        assert!(StagedProtectionSettings::prepare(&paths, &base).unwrap().commit(|| false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);

        let changed = StagedProtectionSettings::prepare(&paths, &base).unwrap().commit(|| true).unwrap().unwrap();
        assert!(!changed.armed());
        assert_eq!(changed.screens, base.screens);
        assert_eq!(changed.apps, base.apps);
        assert!(StagedProtectionSettings::prepare(&paths, &base).is_err());
        assert!(StagedProtectionSettings::prepare(&paths, &changed).unwrap().commit(|| true).unwrap().is_none());

        let mut legacy = serde_json::to_value(&base).unwrap();
        legacy.as_object_mut().unwrap().remove("mode");
        let legacy = serde_json::to_vec_pretty(&legacy).unwrap();
        native::save_file(&path, &legacy).unwrap();
        assert!(StagedProtectionSettings::prepare(&paths, &base).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), legacy);
        assert!(!root.path().join("oled.before-alpha17.json").exists());
        assert!(!paths.profile.exists() && !paths.prefs.exists());
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    #[test]
    fn pinned_oled_file_rejects_external_replacement_even_for_noop() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::new("inert".into(), root.path().into(), true);
        let path = root.path().join("oled.json");
        let settings = Settings::default();
        let original = serde_json::to_vec(&settings).unwrap();
        native::save_file(&path, &original).unwrap();
        let mut stage = StagedProtectionSettings::prepare(&paths, &settings).unwrap();
        // Windows refuses ordinary replacement while the verified leaf
        // handle is open (even with delete-sharing). Simulate an identity
        // replacement independently by giving the guard a stale file ID.
        assert!(native::save_file(&path, &original).is_err());
        stage.pinned.mismatch_identity_for_test();
        assert!(stage.commit(|| true).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(StagedProtectionSettings::prepare(&paths, &settings).is_err());
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    #[test]
    fn staged_oled_disable_refuses_mixed_legacy_and_preserves_force_off_bytes() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::new("inert".into(), root.path().into(), true);
        let path = root.path().join("oled.json");
        let off = b"{\"mode\":\"force_off\",\"enabled\":true,\"screens\":[],\"apps\":[]}\n";
        let saved: Settings = serde_json::from_slice(off).unwrap();
        native::save_file(&path, off).unwrap();
        assert!(StagedProtectionSettings::prepare(&paths, &saved).unwrap().commit(|| true).unwrap().is_none());
        assert_eq!(std::fs::read(&path).unwrap(), off);

        for legacy in [
            br#"{"mode":"follow","apps":[{"exe":"editor.exe","foreground":true,"pause":true}]}"#.as_slice(),
            br#"{"mode":"follow","apps":[{"exe":"editor.exe","foreground":true,"action":true}]}"#.as_slice(),
        ] {
            let saved: Settings = serde_json::from_slice(legacy).unwrap();
            native::save_file(&path, legacy).unwrap();
            assert!(StagedProtectionSettings::prepare(&paths, &saved).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), legacy);
        }
    }

    #[cfg(any(debug_assertions, pressense_transient))]
    #[test]
    fn oled_stage_pins_ancestor_against_actual_rename_and_uses_same_writer_lease() {
        let root = tempfile::tempdir().unwrap();
        let parent = root.path().join("before");
        let paths = Paths::new("inert".into(), parent.join("profile"), true);
        std::fs::create_dir_all(&paths.root).unwrap();
        let saved = Settings::default();
        let stage = StagedProtectionSettings::prepare(&paths, &saved).unwrap();
        assert!(std::fs::rename(&parent, root.path().join("after")).is_err());
        assert!(native::profile_writer(&paths).is_err());
        assert!(stage.commit(|| true).unwrap().is_none());
        assert!(native::profile_writer(&paths).is_ok());
        std::fs::rename(&parent, root.path().join("after")).unwrap();
    }

    #[test]
    fn timeout_accepts_both_accessible_value_patterns_only_while_enabled() {
        use eframe::egui::{self, accesskit::{Action, ActionData, ActionRequest}};
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut screen = Screen::new("A".into());
        let draw = |s: &mut Screen, enabled, events| {
            ctx.run(egui::RawInput { events, ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.add_enabled_ui(enabled, |ui| screen_controls(ui, s, false));
                });
            })
        };
        let tree = draw(&mut screen, true, vec![]).platform_output.accesskit_update.unwrap();
        let target = tree.nodes.iter().find(|(_, n)| n.numeric_value() == Some(30.)).unwrap().0;
        let edit = |data| vec![egui::Event::AccessKitActionRequest(ActionRequest {
            action: Action::SetValue, target, data: Some(data),
        })];
        draw(&mut screen, true, edit(ActionData::NumericValue(15.)));
        assert_eq!(screen.seconds, 15);
        draw(&mut screen, true, edit(ActionData::Value("3".into())));
        assert_eq!(screen.seconds, 3);
        draw(&mut screen, false, edit(ActionData::NumericValue(20.)));
        assert_eq!(screen.seconds, 3);
        draw(&mut screen, false, edit(ActionData::Value("20".into())));
        assert_eq!(screen.seconds, 3);
        draw(&mut screen, true, edit(ActionData::Value("bad".into())));
        assert_eq!(screen.seconds, 3);
    }
    #[test]
    fn only_a_checked_list_offers_add_screen() {
        use eframe::egui;
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new("unused".into(), tmp.path().to_owned(), true);
        let ctx = egui::Context::default();
        let mut app = Controller::default();
        let screens = [("Office  SDR".to_string(), "A".to_string())];
        let names = std::collections::HashMap::from([("a".to_string(), "Office  SDR".to_string())]);
        for checked in [true, false] {
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    app.panel(ui, &paths, &screens, &names, checked);
                });
            });
            let has = |label: &str| output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == label)
            });
            assert_eq!(has("Add Office  SDR"), checked);
            assert!(has("Refresh screens"));
        }
    }
    #[test]
    fn saved_screen_requires_current_exact_id_and_retains_only_a_label() {
        let mut names = std::collections::HashMap::new();
        let row = screen_row("A", 1, &[], &names, false);
        assert!(row.hint.unwrap().contains("not checked"));
        names.insert("a".into(), "Studio  Display 1  SDR".into());
        let screens = [("Studio  Display 1  SDR".into(), "B".into())];
        let row = screen_row("A", 1, &screens, &names, true);
        assert_eq!(row.label, "Studio");
        assert!(row.hint.unwrap().contains("Disconnected"));
        assert!(screen_row("A", 1, &screens, &names, false).hint.unwrap().contains("out of date"));
        assert!(screen_row("B", 2, &screens, &names, true).hint.is_none());
        assert!(screen_row("B", 2, &screens, &names, false).hint.is_some());
        assert!(screen_row("A", 1, &[("Unknown".into(), "A".into())], &names, true).hint.unwrap().contains("detected"));
    }
    #[test]
    fn legacy_rules_have_a_verified_rollback_before_migration() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new("unused".into(), tmp.path().to_owned(), true);
        let file = tmp.path().join("oled.json");
        let backup = tmp.path().join("oled.before-alpha17.json");
        let old = br#"{"enabled":false,"screens":[],"apps":[{"exe":"video.exe","foreground":true,"pause":true}]}"#;
        std::fs::write(&file, old).unwrap();
        let ctx = eframe::egui::Context::default();
        let mut app = Controller::open(&paths, &ctx, true, true);
        let mut next = app.settings.clone();
        assert_eq!(next.apps[0].action, Action::Off);
        next.apps[0].foreground = false;
        std::fs::write(&backup, b"older").unwrap();
        assert!(app.update(&paths, &ctx, next.clone()).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), old);
        std::fs::rename(&backup, tmp.path().join("earlier")).unwrap();
        app.update(&paths, &ctx, next.clone()).unwrap();
        assert_eq!(Controller::load(&paths).unwrap(), next);
        next.apps.clear();
        next.screens.push(Screen::new("A".into()));
        for mode in [Mode::ForceOn, Mode::Follow, Mode::ForceOn] {
            next.mode = mode;
            next.screens[0].seconds += 1;
            app.update(&paths, &ctx, next.clone()).unwrap();
            assert_eq!(Controller::load(&paths).unwrap(), next);
        }
        assert_eq!(std::fs::read(&backup).unwrap(), old);
    }
    #[test]
    fn cover_order_is_bounded_and_recovers_without_reapplying_brightness() {
        let mut applied = Applied {
            cover: Some(Cover(0)),
            next_raise: 1000,
            fallback: false,
            failed: false,
        };
        applied.maintain(999, |_| panic!("early"));
        applied.maintain(1000, |_| false);
        assert!(applied.failed);
        applied.maintain(1999, |_| panic!("busy retry"));
        applied.maintain(2000, |_| true);
        assert!(!applied.failed);
        applied.cover = None;
        applied.maintain(3000, |_| panic!("no window"));
        assert!(!applied.retry_due(3000));
        applied.failed = true;
        assert!(!applied.retry_due(2999));
        assert!(applied.retry_due(3000));
    }

    #[test]
    fn wedged_native_probe_has_a_deadline_and_no_overlap() {
        let (tx, rx) = mpsc::channel();
        let start = Instant::now();
        assert_eq!(
            driver(move || rx.recv_timeout(Duration::from_secs(5)).ok()),
            None
        );
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(
            driver(|| -> Option<u8> { panic!("overlapping native probe") }),
            None
        );
        tx.send(1).unwrap();
        let until = Instant::now() + Duration::from_secs(2);
        while driver(|| Some(42)) != Some(42) {
            assert!(Instant::now() < until);
            std::thread::yield_now();
        }
    }
    #[test]
    fn slow_adapter_drains_off_the_ui_thread() {
        let (release, work) = mpsc::channel();
        let (stop, _) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let _ = work.recv_timeout(Duration::from_secs(3));
        });
        let mut c = Controller {
            worker: Some(Worker {
                stopped: Default::default(),
                stop,
                thread: Some(thread),
                status: Default::default(),
            }),
            ..Default::default()
        };
        c.request_stop();
        assert!(!c.draining.as_ref().unwrap().is_finished());
        let tmp = tempfile::tempdir().unwrap();
        let wait = c.input_barrier(tmp.path().into());
        let job = std::thread::spawn(wait);
        assert!(!job.is_finished());
        release.send(()).unwrap();
        job.join().unwrap().unwrap();
    }
    #[test]
    fn changing_a_at_refresh_keeps_b_covered() {
        let temp = tempfile::tempdir().unwrap();
        let mut engine = Engine {
            playback: Default::default(),
            playback_scope: 0,
            playback_armed: false,
                playback_admission: Default::default(),
            playback_epoch: Default::default(),
            stopped: Default::default(),
            verified_at: 0,
            running: None,
            next_apps: 0,
            claim: None,
            idle: Idle::default(),
            routes: BTreeMap::from([
                ("A".into(), Route::default()),
                ("B".into(), Route::default()),
            ]),
            applied: Default::default(),
            recovery: Recovery::open(temp.path()).unwrap(),
        };
        engine.idle.last = BTreeMap::from([("A".into(), 0), ("B".into(), 300)]);
        engine.applied.insert(
            "B".into(),
            Applied {
                cover: Some(Cover(0)),
                failed: false,
                fallback: false,
                next_raise: 2500,
            },
        );
        engine.invalidate("A");
        assert!(engine.applied["B"].cover.is_some());
        assert_eq!(engine.idle.last["B"], 300);
        engine.routes.insert("A".into(), Route::default());
        engine.idle.last.insert("A".into(), 0);
        engine.replace_routes(BTreeMap::from([("B".into(), Route::default())]));
        assert_eq!(engine.idle.last, BTreeMap::from([("B".into(), 300)]));
        assert!(engine.applied["B"].cover.is_some());
    }
    #[test]
    fn pending_cover_rechecks_cancellation_and_selected_activity() {
        let mut p = Permit {
            playback: None,
            playback_choice: None,
            policy: None,
            hits: 0,
            stopped: Default::default(),
            screen: Screen::new("A".into()),
            route: Route {
                rect: Rect {
                    left: 0,
                    top: 0,
                    right: 100,
                    bottom: 100,
                },
                ..Default::default()
            },
            tick: 2,
        };
        let elsewhere = || {
            Some(Sample {
                pointer: Point { x: 100, y: 40 },
                tick: 3,
                ..Default::default()
            })
        };
        assert!(p.valid(elsewhere()));
        let policy: Settings = serde_json::from_str(r#"{"enabled":true,"apps":[{"exe":"video.exe","foreground":true,"pause":true}]}"#).unwrap();
        p.policy = Some(Arc::new(policy));
        assert!(p.matches_policy(Some("music.exe"), None));
        assert!(!p.matches_policy(Some("video.exe"), None));
        assert!(!p.matches_policy(None, None));
        let policy: Settings = serde_json::from_str(r#"{"enabled":true,"screens":[{"id":"A","enabled":true,"seconds":30,"pointer":true,"focus":false,"input":false,"blackout":true,"brightness":null}],"apps":[{"exe":"a.exe","foreground":true,"action":"inherit","playback":"require"},{"exe":"b.exe","foreground":true,"action":"inherit","playback":"ignore"},{"exe":"c.exe","foreground":true,"action":"inherit","playback":"require"}]}"#).unwrap();
        p.hits = 1;
        p.playback_choice = Some(policy.playback_choice(1));
        p.policy = Some(Arc::new(policy));
        assert!(p.matches_policy(Some("a.exe"), None));
        assert!(!p.matches_policy(Some("b.exe"), None)); // Same screen, different gate.
        assert!(!p.matches_policy(Some("c.exe"), None)); // Same gate, different explicit rule.
        assert!(!p.valid(None));
        assert!(!p.valid(Some(Sample::default())));
        p.screen.input = true;
        assert!(!p.valid(elsewhere()));
        p.screen.input = false;
        p.stopped.store(true, std::sync::atomic::Ordering::Release);
        assert!(!p.valid(elsewhere()));
    }
    #[test]
    fn edges_and_overlap() {
        let r = Rect {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        let mut s = Sample {
            pointer: Point { x: -1920, y: 0 },
            focus: Rect {
                left: 0,
                top: 0,
                right: 50,
                bottom: 50,
            },
            tick: 0,
        };
        assert!(r.activity(&s).pointer && !r.activity(&s).focus);
        s.pointer.x = 0;
        s.focus.left = -1;
        assert!(!r.activity(&s).pointer && r.activity(&s).focus);
    }
    #[test]
    fn opt_in_roundtrip_and_revision_conflict() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new("unused".into(), tmp.path().into(), true);
        let ctx = eframe::egui::Context::default();
        let mut app = Controller::open(&paths, &ctx, true, false);
        let mut stale = Controller::open(&paths, &ctx, true, false);
        assert!(!app.settings.enabled && !paths.root.join("oled.json").exists());
        let mut next = app.settings.clone();
        next.screens.push(Screen::new("A".into()));
        app.update(&paths, &ctx, next.clone()).unwrap();
        next.enabled = true;
        assert!(stale.update(&paths, &ctx, next.clone()).is_err());
        app.update(&paths, &ctx, next.clone()).unwrap();
        assert_eq!(Controller::load(&paths).unwrap(), next);
        assert!(app.worker.is_none());
        assert!(!paths.prefs.exists() && !paths.profile.exists());
    }
}


impl Controller {
    pub fn panel(
        &mut self,
        ui: &mut eframe::egui::Ui,
        paths: &Paths,
        displays: &[(String, String)],
        names: &std::collections::HashMap<String, String>,
        checked: bool,
    ) -> bool {
        use super::settings_view::{Intent, View};
        let intents = View {
            status: self.status(),
            settings: &self.settings,
            error: &self.error,
            restoring: self.restoring(),
            suspended: self.suspended,
            running: self.worker.is_some(),
            focus: std::mem::take(&mut self.focus),
            choices: &mut self.choices,
            filter: &mut self.filter,
            displays,
            names,
            checked,
        }.render(ui);
        let mut refresh = false;
        for intent in intents {
            match intent {
                Intent::RefreshScreens => refresh = true,
                Intent::ListApps => {
                    self.choices = if self.available {
                        apps().unwrap_or_default().into_iter().collect()
                    } else { vec!["editor.exe".into(), "movie.exe".into()] };
                    if self.choices.is_empty() {
                        self.error = "No apps available. Retry from the local desktop.".into();
                    }
                    ui.ctx().request_repaint();
                }
                Intent::Apply(next) => {
                    if let Err(reason) = self.update(paths, ui.ctx(), next) { self.error = reason; }
                }
            }
        }
        refresh
    }
}


#[cfg(test)]
#[test]
fn oled_session_reports_held_recovery_before_worker_gets_its_first_turn() {
    let initial = recovery_status(2);
    assert_eq!(initial.pending, 2);
    assert_eq!(initial.covered, 0);
    assert_eq!(recovery_status(0).pending, 0);
}
