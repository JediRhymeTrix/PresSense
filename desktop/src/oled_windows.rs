use super::*;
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
    fn ps_oled_raise(window: usize) -> bool;
    fn ps_oled_close(window: usize);
    fn ps_oled_foreground(name: *mut u16) -> bool;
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
    if window != 0
        && (route(id).as_ref() != Some(r) || !permit.fresh() || !unsafe { ps_oled_show(window, r) })
    {
        unsafe { ps_oled_close(window) };
        return 0;
    }
    window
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

#[derive(Default, Clone)]
struct Status {
    covered: usize,
    fallback: usize,
    unavailable: usize,
    pending: usize,
    pause_reason: Option<&'static str>,
    paused_by: Option<usize>,
    recent: Option<String>,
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
    fn maintain(&mut self, now: u64, raise: impl FnOnce(usize) -> bool) {
        if let Some(cover) = &self.cover {
            if now >= self.next_raise {
                self.next_raise = now + 1000;
                self.failed = !raise(cover.0);
            }
        }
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
    }
    fn matches_policy(&self, front: Option<&str>, running: Option<&BTreeSet<String>>) -> bool {
        self.policy.as_ref().is_none_or(|p| {
            p.matches(front, running).is_ok_and(|bits| bits == self.hits ||
                p.effective(bits).screens.iter().any(|s| s == &self.screen))
        })
    }
    fn fresh(&self) -> bool {
        if self.stopped.load(std::sync::atomic::Ordering::Acquire) { return false; }
        if let Some(policy) = &self.policy {
            let running = policy.apps.iter().any(|r| !r.foreground).then(apps).flatten();
            let front = policy.apps.iter().any(|r| r.foreground).then(foreground).flatten();
            if !self.matches_policy(front.as_deref(), running.as_ref()) { return false; }
        }
        self.valid(sample(self.screen.focus))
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
    fn clear(&mut self) {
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
            return;
        }
        let follow = settings.mode == Mode::Follow;
        if !active() {
            self.clear();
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
                state.pause_reason = Some(reason.reason);
                state.paused_by = reason.rule;
                return;
            }
        };
        let rules_changed = cache.as_ref().is_none_or(|(bits, _)| *bits != hits);
        if rules_changed {
            let next = settings.effective(hits);
            if let Some((_, prev)) = cache.as_ref() {
                self.idle.reset_changed(prev, &next);
            }
            *cache = Some((hits, next));
        }
        let baseline = settings;
        let settings = &cache.as_ref().unwrap().1;
        let need = settings.screens.iter().any(|s| s.enabled && s.focus);
        let Some(input) = sample(need) else {
            self.clear();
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
        let desired = self.idle.step(settings, now, input.tick, &screens);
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
            };
            let retry = if let Some(applied) = self.applied.get_mut(&s.id) {
                if !retry {
                    if permit.fresh() {
                        applied.maintain(now, |window| unsafe { ps_oled_raise(window) });
                    } else {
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
        state.covered = self.applied.values().filter(|a| !a.failed).count();
        state.fallback = self
            .applied
            .values()
            .filter(|a| a.fallback && !a.failed)
            .count();
        state.unavailable += self.applied.values().filter(|a| a.failed).count();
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

fn start(root: PathBuf, settings: Settings, ctx: eframe::egui::Context) -> Result<Worker, String> {
    use std::os::windows::fs::OpenOptionsExt;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .share_mode(0)
        .open(root.join(".oled-owner.lock"))
        .map_err(|_| "Another window owns OLED protection or the profile is read-only.")?;
    let owner = Claim::take(true)
        .ok_or("OLED protection is busy in another window. Use one PresSense profile at a time.")?;
    let recovery = Recovery::open(&root).ok_or("Check the saved brightness recovery file.")?;
    let (stop, rx) = mpsc::channel();
    let status = Arc::new(Mutex::new(Status::default()));
    let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancel = stopped.clone();
    let shared = status.clone();
    let thread = std::thread::Builder::new()
        .name("OLED displays".into())
        .spawn(move || {
            let _lock = (lock, owner);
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
            };
            let start = Instant::now();
            let mut cache = None;
            let mut next_route = 0;
            let mut status = Status::default();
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
                    status.covered,
                    status.fallback,
                    status.unavailable,
                    status.pause_reason,
                    status.paused_by,
                    status.pending,
                ) != (
                    next.covered,
                    next.fallback,
                    next.unavailable,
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
    available: bool,
    worker: Option<Worker>,
    worker_context: eframe::egui::Context,
    draining: Option<std::thread::JoinHandle<()>>,
    choices: Vec<String>,
    filter: String,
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
        if (self.settings.armed() || self.pending > 0) && !self.suspended {
            match start(paths.root.clone(), self.settings.clone(), self.worker_context.clone()) {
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
        drop(guard);
        self.settings = next;
        self.error.clear();
        self.refresh(paths, ctx);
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
    pub fn summary(&self) -> serde_json::Value {
        let s = self.status();
        serde_json::json!({"enabled":self.settings.armed(),"default_enabled":self.settings.enabled,"mode":self.settings.mode,"restoring":self.restoring(),"monitoring":self.settings.armed() && self.worker.is_some(),"paused":s.pause_reason.is_some() || self.suspended,
        "screens":self.settings.screens.iter().filter(|x|x.enabled).count(),"rules":self.settings.apps.len(),
        "protected":s.covered,"fallback":s.fallback,"unavailable":s.unavailable,"restore_pending":s.pending,
        "settings_error":!self.error.is_empty()})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

struct ScreenRow {
    label: String,
    advanced: bool,
    hint: Option<&'static str>,
}

fn screen_row(
    id: &str,
    number: usize,
    displays: &[(String, String)],
    names: &std::collections::HashMap<String, String>,
    checked: bool,
) -> ScreenRow {
    if let Some((label, _)) = displays.iter().find(|(_, path)| path == id).filter(|_| checked) {
        let advanced = label.ends_with(ADVANCED_BLACKOUT);
        let supported = advanced || label.ends_with("  SDR") || label.ends_with(" · simulated");
        return ScreenRow {
            label: label.clone(),
            advanced,
            hint: (!supported).then_some("Screen detected. Check the extended layout and color mode, then refresh screens."),
        };
    }
    let label = names.get(&id.to_ascii_lowercase())
        .map(|name| name.split("  ").next().unwrap_or(name).to_owned())
        .unwrap_or_else(|| format!("Saved screen {number}"));
    let hint = if checked {
        "Disconnected or inactive at the last check. Reconnect this screen and refresh. Your choices are saved."
    } else if !names.is_empty() {
        "Screen list out of date. Refresh to check this screen."
    } else {
        "Screen list not checked yet. Choose Find screens to see this screen’s settings."
    };
    ScreenRow { label, advanced: false, hint: Some(hint) }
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
        use eframe::egui;
        let status = self.status();
        let mut next = self.settings.clone();
        let mut list = false;
        if std::mem::take(&mut self.focus) {
            ui.scroll_to_cursor(Some(egui::Align::TOP));
        }
        ui.horizontal_wrapped(|ui| {
            ui.strong("OLED protection");
            ui.selectable_value(&mut next.mode, Mode::Follow, "Follow app rules");
            ui.selectable_value(&mut next.mode, Mode::ForceOn, "Force on");
            ui.selectable_value(&mut next.mode, Mode::ForceOff, "Force off");
        });
        if next.mode == Mode::Follow {
            ui.checkbox(&mut next.enabled, "Protect by default");
        } else {
            ui.label("App rules are ignored. Force on uses the screens selected below.");
        }
        ui.label("Each screen returns on its selected activity. Move the pointer before clicking. Use the tray or shortcut to turn protection off.");
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, &self.error);
        }
        if self.restoring() {
            ui.label("Waiting for the previous display operation to finish…");
        }
        if status.pending > 0 {
            ui.label("Brightness restore pending. Check the screen connection, SDR mode and DDC/CI brightness support.");
        }
        if next.armed() {
            if self.suspended {
                ui.label(
                    "Protection paused. Check monitoring or wait for the current task to finish.",
                );
            } else if let Some(reason) = status.pause_reason {
                if let Some(rule) = status.paused_by.and_then(|i| self.settings.apps.get(i)) {
                    let when = if rule.foreground { "in front" } else { "running" };
                    ui.label(format!("Paused by {} ({when}). See App rules.", rule.exe));
                } else {
                    ui.label(reason);
                }
            } else if self.worker.is_some() {
                ui.label(format!(
                    "{} protected now · {} using software fallback · {} unavailable",
                    status.covered, status.fallback, status.unavailable
                ));
            }
        }
        let mut remove = None;
        for (i, s) in next.screens.iter_mut().enumerate() {
            let ScreenRow { label, advanced, hint } = screen_row(&s.id, i + 1, displays, names, checked);
            ui.push_id(("oled",i),|ui|{
                ui.separator();
                ui.horizontal_wrapped(|ui|{
                    ui.checkbox(&mut s.enabled,label);
                    if ui.small_button("Remove").clicked(){remove=Some(i)}
                });
                if let Some(hint) = hint {
                    ui.label(hint);
                    return;
                }
                ui.add_enabled_ui(s.enabled,|ui|screen_controls(ui,s,advanced));
            });
        }
        if let Some(i) = remove {
            next.remove_screen(i);
        }
        next.turn_off_if_empty(self.settings.enabled);
        ui.horizontal_wrapped(|ui| {
            list = ui
                .button(if displays.is_empty() && names.is_empty() {
                    "Find screens"
                } else {
                    "Refresh screens"
                })
                .clicked();
            if !checked { return; }
            for (label, id) in displays {
                if !next.screens.iter().any(|s| &s.id == id)
                    && ui.button(format!("Add {label}")).clicked()
                {
                    next.screens.push(Screen::new(id.clone()));
                }
            }
        });
        ui.label("Advanced color supports Blackout only on identified extended screens. Dim and monitor brightness require SDR. Unknown or mirrored screens stay untouched.");
        ui.collapsing("App rules",|ui|{
            ui.label("Off wins. Only for limits the default to matching apps. On can start protection even when the default is off.");
            ui.label("For the same screen, In front wins, then the first matching Running rule. Rules use app names, never window titles.");
            let mut remove=None;
            for (i,r) in next.apps.iter_mut().enumerate(){
                ui.push_id(i,|ui|{
                    ui.horizontal_wrapped(|ui|{
                        ui.strong(&r.exe);
                        ui.selectable_value(&mut r.foreground,true,"In front");
                        ui.selectable_value(&mut r.foreground,false,"Running");
                        if ui.small_button("Remove rule").clicked(){remove=Some(i)}
                    });
                    ui.horizontal_wrapped(|ui|{
                        ui.label("Protection");
                        ui.selectable_value(&mut r.action,Action::Inherit,"Use default");
                        ui.selectable_value(&mut r.action,Action::On,"On");
                        ui.selectable_value(&mut r.action,Action::Off,"Off");
                        ui.selectable_value(&mut r.action,Action::Only,"Only for");
                    });
                    if r.action!=Action::Off {
                        eframe::egui::CollapsingHeader::new(format!("Customize screens ({})",r.overrides.len())).id_salt("custom").show(ui,|ui|{
                            if next.screens.is_empty(){ui.label("Add a screen above first.");}
                            for (j,base) in next.screens.iter().enumerate(){
                                let row = screen_row(&base.id, j + 1, displays, names, checked);
                                ui.push_id(&base.id,|ui|customize(ui,r,base,&row));
                            }
                        });
                    }
                });
            }
            if let Some(i)=remove{next.apps.remove(i);}
            let mut add=None;
            if let Some(name)=status.recent.filter(|name|!next.apps.iter().any(|r|r.exe==*name)){
                if ui.button(format!("Add recent app · {name}")).clicked(){add=Some(name)}
            }
            ui.horizontal_wrapped(|ui|{
                if ui.button("Choose running app").clicked(){
                    self.choices=if self.available{apps().unwrap_or_default().into_iter().collect()}else{vec!["editor.exe".into(),"movie.exe".into()]};
                    if self.choices.is_empty(){self.error="No apps available. Retry from the local desktop.".into();}
                }
                if !self.choices.is_empty() && ui.button("Close list").clicked(){self.choices.clear();self.filter.clear();}
            });
            if !self.choices.is_empty(){
                ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Filter by app name"));
                let query=self.filter.to_lowercase();
                egui::ScrollArea::vertical().max_height(140.).id_salt("oled-picker").show(ui,|ui|{
                    for name in self.choices.iter().filter(|n|n.contains(&query) && !next.apps.iter().any(|r|r.exe==**n)){
                        if ui.selectable_label(false,name).clicked(){add=Some(name.clone())}
                    }
                });
            }
            if let Some(exe)=add{next.apps.push(Rule{exe,foreground:true,action:Action::Inherit,overrides:Default::default()});self.choices.clear();self.filter.clear();}
        });
        if next != self.settings {
            if let Err(reason) = self.update(paths, ui.ctx(), next) {
                self.error = reason
            }
        }
        list
    }
}

fn screen_controls(ui: &mut eframe::egui::Ui, s: &mut Screen, advanced: bool) {
    use eframe::egui;
    ui.horizontal_wrapped(|ui| {
        let label = ui.label("After");
        let mut seconds = s.seconds;
        let delay = ui.add(egui::DragValue::new(&mut seconds).range(1..=86400).suffix(" s"))
            .labelled_by(label.id);
        if delay.enabled() {
            // egui 0.31 handles UI Automation RangeValue. Value sends text instead.
            use egui::accesskit::{Action, ActionData};
            let text = ui.input(|input| {
                input.accesskit_action_requests(delay.id, Action::SetValue)
                    .filter_map(|request| match &request.data {
                        Some(ActionData::Value(text)) => text.trim().trim_end_matches('s').trim().parse::<u32>().ok(),
                        _ => None,
                    }).last()
            });
            s.seconds = text.unwrap_or(seconds).clamp(1, 86400);
        }
        if ui.selectable_label(s.blackout, "Blackout").clicked() && (!s.blackout || advanced) {
            s.blackout = true;
            s.brightness = None;
        }
        if !advanced && ui.selectable_label(!s.blackout, "Dim").clicked() && s.blackout {
            s.blackout = false;
            s.brightness = Some(15);
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("Keep active while");
        ui.checkbox(&mut s.pointer, "Pointer is here");
        ui.checkbox(&mut s.focus, "Focused window overlaps");
        ui.checkbox(&mut s.input, "Using any screen");
    });
    if advanced {
        if !s.software_only() {
            ui.label("Brightness control is paused. Choose Blackout to use this screen without changing its brightness.");
        }
    } else if s.blackout {
        let mut lower = s.brightness.is_some();
        if ui
            .checkbox(
                &mut lower,
                "Also lower monitor brightness to minimum (DDC/CI)",
            )
            .changed()
        {
            s.brightness = lower.then_some(0);
        }
    } else if let Some(value) = &mut s.brightness {
        ui.horizontal_wrapped(|ui| {
            ui.label("Brightness");
            ui.add(egui::DragValue::new(value).range(1..=99).suffix("%"));
        });
    }
    if !advanced && s.brightness.is_some() {
        ui.label("Changes the monitor’s brightness. If DDC/CI is unavailable, PresSense uses a software overlay. Check brightness manually after an interruption.");
    }
}

fn customize(ui: &mut eframe::egui::Ui, r: &mut Rule, base: &Screen, row: &ScreenRow) {
    let mut o = r.overrides.get(&base.id).copied().unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        ui.strong(&row.label);
        ui.selectable_value(
            &mut o.enabled,
            None,
            if base.enabled {
                "Default (on)"
            } else {
                "Default (off)"
            },
        );
        ui.selectable_value(&mut o.enabled, Some(true), "On");
        ui.selectable_value(&mut o.enabled, Some(false), "Off");
        if o != Overrides::default() && ui.small_button("Reset screen").clicked() {
            o = Overrides::default();
        }
    });
    let before = base.customized(o);
    let advanced = row.advanced;
    if before.enabled && row.hint.is_none()
    {
        let mut edited = before.clone();
        screen_controls(ui, &mut edited, advanced);
        if edited.seconds != before.seconds {
            o.seconds = Some(edited.seconds)
        }
        if edited.sources() != before.sources() {
            o.activity = Some(edited.sources())
        }
        if edited.method() != before.method() {
            o.method = Some(edited.method())
        }
        ui.horizontal_wrapped(|ui| {
            ui.weak("Unchanged settings follow the defaults.");
            if o.seconds.is_some() && ui.small_button("Reset delay").clicked() {
                o.seconds = None
            }
            if o.activity.is_some() && ui.small_button("Reset activity").clicked() {
                o.activity = None
            }
            if o.method.is_some() && ui.small_button("Reset method").clicked() {
                o.method = None
            }
        });
    } else if let Some(hint) = row.hint {
        ui.label(hint);
    }
    if o == Overrides::default() {
        r.overrides.remove(&base.id);
    } else {
        r.overrides.insert(base.id.clone(), o);
    }
}
