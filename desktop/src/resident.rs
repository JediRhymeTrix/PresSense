//! Windows: the tray service owns Desktop; each settings window owns
//! just one eframe renderer. The desktop never relinquishes the device owner,
//! named pipe, settings, review state, or background workers when hiding.
use super::{egui, platform, probe_trace, theme, Desktop};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{ERROR_SUCCESS, WAIT_FAILED, WAIT_TIMEOUT},
    System::{
        Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD},
        Threading::GetCurrentThreadId,
    },
    UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
        WindowsAndMessaging::{
            DispatchMessageW, MsgWaitForMultipleObjectsEx, PeekMessageW, PostThreadMessageW,
            SystemParametersInfoW, TranslateMessage, MSG, MWMO_INPUTAVAILABLE, PM_NOREMOVE,
            PM_REMOVE, QS_ALLINPUT, SPI_GETHIGHCONTRAST, WM_DISPLAYCHANGE, WM_QUIT,
        },
    },
};
use winit::platform::windows::EventLoopBuilderExtWindows;

#[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
struct TopologyWindow(windows_sys::Win32::Foundation::HWND);

#[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
unsafe extern "C" {
    fn ps_view_topology_open(wake: u32) -> windows_sys::Win32::Foundation::HWND;
    fn ps_view_topology_epoch() -> u64;
    fn ps_view_topology_close(window: windows_sys::Win32::Foundation::HWND);
}

#[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
impl TopologyWindow {
    fn open() -> Option<Self> {
        let window = unsafe { ps_view_topology_open(WORKER_WAKE) };
        (!window.is_null()).then_some(Self(window))
    }

    fn epoch(&self) -> u64 { unsafe { ps_view_topology_epoch() } }
}

#[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
impl Drop for TopologyWindow {
    fn drop(&mut self) { unsafe { ps_view_topology_close(self.0); } }
}

type StartupResult = Result<Desktop, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Default)]
struct Schedule(Mutex<Option<Instant>>);

const WORKER_WAKE: u32 = platform::TRAY_QUEUE_MESSAGE + 1;

impl Schedule {
    fn note(&self, target: Instant) -> bool {
        let mut slot = self.0.lock().unwrap_or_else(|poison| poison.into_inner());
        if slot.is_some_and(|current| current <= target) { return false; }
        *slot = Some(target);
        true
    }

    fn next(&self) -> Option<Instant> {
        *self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    fn consume_due(&self, now: Instant) {
        let mut slot = self.0.lock().unwrap_or_else(|poison| poison.into_inner());
        if slot.is_some_and(|due| due <= now) { *slot = None; }
    }
}

fn timeout_ms(due: Instant, now: Instant) -> u32 {
    let remaining = due.saturating_duration_since(now);
    remaining.as_nanos().div_ceil(1_000_000).min(u128::from(u32::MAX - 1)) as u32
}

fn wait_owner_inputs(timeout: u32, child: Option<windows_sys::Win32::Foundation::HANDLE>) -> Result<bool, String> {
    let (count, handles) = match child.as_ref() {
        None => (0, std::ptr::null()),
        Some(handle) => (1, std::ptr::from_ref(handle)),
    };
    let result = unsafe { MsgWaitForMultipleObjectsEx(count, handles, timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
    if result == WAIT_FAILED { return Err(std::io::Error::last_os_error().to_string()); }
    debug_assert!(result <= count || result == WAIT_TIMEOUT);
    Ok(child.is_some() && result == 0)
}

#[cfg(any(debug_assertions, pressense_transient))]
pub(crate) fn wait_view_exit_probe(child: windows_sys::Win32::Foundation::HANDLE) -> bool {
    // The headless probe does not create or dispatch any windows. On its own
    // clean thread queue the same native wait can only see exit or a deadline.
    wait_owner_inputs(3000, Some(child)).unwrap_or(false)
}

pub(crate) fn system_theme() -> egui::Theme {
    let mut contrast = HIGHCONTRASTW {
        cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
        dwFlags: 0,
        lpszDefaultScheme: std::ptr::null_mut(),
    };
    let key: Vec<u16> = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let name: Vec<u16> = "AppsUseLightTheme".encode_utf16().chain(Some(0)).collect();
    let mut light = 1u32;
    let mut bytes = std::mem::size_of_val(&light) as u32;
    // Only sample user appearance on startup and OS setting changes; no idle
    // polling or writes. Match winit's light default in high contrast.
    let dark = unsafe {
        let high_contrast = SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            (&mut contrast as *mut HIGHCONTRASTW).cast(),
            0,
        ) != 0 && contrast.dwFlags & HCF_HIGHCONTRASTON != 0;
        !high_contrast && RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut light as *mut u32).cast(),
            &mut bytes,
        ) == ERROR_SUCCESS && light == 0
    };
    if dark { egui::Theme::Dark } else { egui::Theme::Light }
}

fn owner_input(theme: Option<egui::Theme>) -> egui::RawInput {
    egui::RawInput { focused: false, system_theme: theme, ..Default::default() }
}

fn install_waker(ctx: &egui::Context, thread_id: u32) -> Arc<Schedule> {
    let schedule = Arc::new(Schedule::default());
    ctx.set_request_repaint_callback({
        let schedule = schedule.clone();
        move |request| {
            let now = Instant::now();
            if let Some(due) = now.checked_add(request.delay) {
                if schedule.note(due) {
                    unsafe { PostThreadMessageW(thread_id, WORKER_WAKE, 0, 0); }
                }
            }
        }
    });
    schedule
}

struct Resident {
    model: RefCell<Desktop>,
    owner_context: egui::Context,
    window_context: RefCell<Option<egui::Context>>,
    schedule: Arc<Schedule>,
    closing_view: Cell<bool>,
    topology_dirty: Cell<bool>,
    theme: Cell<egui::Theme>,
}

impl Resident {
    fn view_wake(&self, at_deadline: bool) {
        if let Some(ctx) = self.window_context.try_borrow().ok().and_then(|slot| slot.clone()) {
            if let Some(due) = self.schedule.next().filter(|_| at_deadline) {
                ctx.request_repaint_after(due.saturating_duration_since(Instant::now()));
            } else {
                ctx.request_repaint();
            }
        }
    }

    fn update_dormant(&self) {
        self.schedule.consume_due(Instant::now());
        let mut app = self.model.borrow_mut();
        if app.closing { app.update_information.retire(); }
        app.update_information.collect();
        if self.topology_dirty.replace(false) { app.note_display_topology_changed(); }
        let _ = self.owner_context.run(owner_input(Some(self.theme.get())), |ctx| app.update_window(ctx, None));
    }

    fn wait_dormant(&self, timeout_cap: Option<Duration>, child: Option<windows_sys::Win32::Foundation::HANDLE>) -> Result<(), String> {
        let timeout = self.schedule.next().map_or(u32::MAX, |due| timeout_ms(due, Instant::now()));
        let timeout = timeout_cap.map_or(timeout, |cap| timeout.min(
            cap.as_nanos().div_ceil(1_000_000).min(u128::from(u32::MAX - 1)) as u32
        ));
        wait_owner_inputs(timeout, child)?;
        Ok(())
    }

    fn handle_messages(&self) -> bool {
        // A raw Win32 pump services native tray and shortcut windows while no
        // graphics window exists. It runs only while winit is not in control.
        unsafe {
            let mut msg = MSG::default();
            for _ in 0..64 {
                if PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) == 0 { break; }
                if msg.message == WM_QUIT { return false; }
                if msg.message == WM_DISPLAYCHANGE { self.topology_dirty.set(true); }
                if !msg.hwnd.is_null() {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        true
    }
}

#[cfg(debug_assertions)]
pub(crate) fn focus_probe(stage: &str, detail: impl std::fmt::Display) {
    use std::sync::{OnceLock, atomic::{AtomicUsize, Ordering}};
    static ENABLED: OnceLock<bool> = OnceLock::new();
    static LINES: AtomicUsize = AtomicUsize::new(0);
    if *ENABLED.get_or_init(|| std::env::var_os("PRESSENSE_FOCUS_PROBE").as_deref() == Some(std::ffi::OsStr::new("1")))
        && LINES.fetch_add(1, Ordering::Relaxed) < 96
    {
        probe_trace(format_args!("focus {stage} at {:?} {detail}", Instant::now()));
    }
}

#[cfg(any(test, all(pressense_transient, not(debug_assertions))))]
fn queue_failed_renderer_quit(app: &Desktop) {
    // WindowRoute::wake only touches a bound renderer HWND. Failure
    // leaves no HWND, and the resident is already awake on this turn.
    let _ = app.action_tx.send(crate::platform::Action::Quit);
}

struct View(Rc<Resident>);

impl eframe::App for View {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        #[cfg(debug_assertions)]
        focus_probe("view-update", ctx.input(|input| input.viewport().focused.unwrap_or(input.focused)));
        self.0.schedule.consume_due(Instant::now());
        // Egui coalesces worker requests until the next pass on that specific
        // context. Rearm the owner's wake channel while the view drives steps.
        // No widgets or renderer run in this pass.
        let _ = self.0.owner_context.run(owner_input(None), |_| {});
        // Win32 may deliver messages during a native display/tray call. Keep
        // those hooks shallow; only the frame or the dormant pump owns Desktop.
        let mut app = self.0.model.borrow_mut();
        if self.0.topology_dirty.replace(false) { app.note_display_topology_changed(); }
        app.update_window(ctx, Some(frame));
        #[cfg(feature = "verified-app-updates")]
        if !app.closing && !app.hidden {
            let login = app.user_update.as_mut().is_some_and(crate::user_update::Session::first_frame);
            if login {
                if app.prefs.start_at_login && !app.prefs.paused { app.start(ctx); }
                // Use the normal close-to-tray path. Without a tray, keep the window accessible.
                if app.tray.is_some() { ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
            }
            if app.authorize_hdr_after_user_commit() { ctx.request_repaint(); }
        }
        if app.hidden { self.0.closing_view.set(true); }
        if let Some(due) = self.0.schedule.next() {
            ctx.request_repaint_after(due.saturating_duration_since(Instant::now()));
        }
    }
}

pub(crate) fn run(
    title: &str,
    options: eframe::NativeOptions,
    make: impl FnOnce(&egui::Context) -> StartupResult,
) -> Result<(), String> {
    run_with_mode(title, options, make, false)
}

pub(crate) fn run_with_mode(
    title: &str,
    mut options: eframe::NativeOptions,
    make: impl FnOnce(&egui::Context) -> StartupResult,
    _regular_only: bool,
) -> Result<(), String> {
    // Do what winit normally does before any HWND is created, since the tray
    // can now exist before winit. Windows may have applied the same policy
    // from a manifest already; it will then reject resetting it.
    let thread_id = unsafe {
        if !cfg!(test) {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        // Establish the Win32 thread queue before callbacks can post.
        let mut msg = MSG::default();
        PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        GetCurrentThreadId()
    };
    let owner_context = egui::Context::default();
    let schedule = install_waker(&owner_context, thread_id);
    let initial_theme = system_theme();
    let _ = owner_context.run(owner_input(Some(initial_theme)), |_| {});
    let mut app = make(&owner_context).map_err(|error| error.to_string())?;
    let route = app.window_route.clone();
    app.resident_context = Some(owner_context.clone());
    let state = Rc::new(Resident {
        model: RefCell::new(app),
        owner_context,
        window_context: RefCell::new(None),
        schedule,
        closing_view: Cell::new(false),
        topology_dirty: Cell::new(false),
        theme: Cell::new(initial_theme),
    });
    options.run_and_return = true;
    // The pinned eframe caches one winit EventLoop on this thread. Its Windows
    // run-on-demand backend drops every native view when a run returns, while
    // our Weak hook stays valid across subsequent opens.
    options.event_loop_builder = Some(Box::new({
        let weak = Rc::downgrade(&state);
        let route = route.clone();
        move |builder| {
            builder.with_any_thread(true).with_dpi_aware(false);
            builder.with_msg_hook(move |raw| {
                let Some(msg) = (unsafe { raw.cast::<MSG>().as_ref() }) else { return false; };
                let Some(state) = weak.upgrade() else { return false; };
                #[cfg(debug_assertions)]
                use windows_sys::Win32::UI::WindowsAndMessaging::{WM_KILLFOCUS, WM_NCACTIVATE, WM_SETFOCUS};
                #[cfg(debug_assertions)]
                if route.owns_window(msg.hwnd) && matches!(msg.message, WM_SETFOCUS | WM_KILLFOCUS | WM_NCACTIVATE) {
                    focus_probe("queued-win32", msg.message);
                }
                if msg.message == WM_DISPLAYCHANGE && route.owns_window(msg.hwnd) {
                    state.topology_dirty.set(true);
                    state.view_wake(false);
                }
                let worker_wake = msg.message == WORKER_WAKE && msg.hwnd.is_null();
                let tray_wake = msg.message == platform::TRAY_QUEUE_MESSAGE && route.owns_window(msg.hwnd);
                if !worker_wake && !tray_wake { return false; }
                state.view_wake(worker_wake);
                true
            });
        }
    }));
    let mut builder = Some(options);
    let view_options = builder.as_ref().unwrap().clone();

    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut remote_view: Option<crate::view_process::ViewProcess> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut remote_fallback = false;
    #[cfg(all(pressense_transient, not(debug_assertions), not(test)))]
    let mut failed_view_quit = false;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut no_tray_retried = false;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut scoped_preview: Option<crate::view_process::PreviewLease> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut pending_camera: Option<(crate::view_settings::Request, crate::view_process::FocusProof, crate::view_camera::Discovery)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut camera_test: Option<(crate::view_settings::Request, crate::view_process::FocusProof,
        u64, Instant, crate::view_camera::Verification)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut camera_test_reply: Option<(u64, crate::view_camera::TestReply)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut camera_listing: Option<(crate::view_camera::Listing, crate::view_process::FocusProof, Instant)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut camera_status: Option<(u64, crate::view_camera::DiscoveryStatus)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut pending_effect: Option<(crate::view_settings::Request, crate::view_process::FocusProof, [u8;32], crate::effect_preview::Job)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut pending_display: Option<(crate::view_settings::Request, crate::view_process::FocusProof, u64, [u8; 32], super::display_scan::ScopedDisplayCheck)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut saver_offer: Option<(u64, crate::view_process::FocusProof, [u8;32], Instant)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut display_reply: Option<(u64, super::settings_view::DisplayReadReply)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut tune_draft: Option<(crate::view_process::FocusProof, crate::tuning::view_tune::Session)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut tune_seed: Option<([u8; 32], crate::tuning_model::Draft)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut tune_draft_id = 0u64;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut tune_reply: Option<(u64, crate::tuning::view_tune::Reply)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut wake_prepare = None::<(crate::view_wake_route::ReadScope, crate::view_wake_route::Prepare)>;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut wake_result = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut wake_offer: Option<crate::view_wake_route::PreparedReceipt> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut next_wake_ticket = 0u64;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut setup_listing: Option<(crate::view_process::FocusProof, crate::wizard::view_setup::Listing)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut setup_listing_id = 0u64;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut setup_binding = None::<(crate::view_process::FocusProof, u64, [u8; 32], crate::wizard::view_setup::Select)>;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut setup_check = crate::wizard::view_setup::CheckView::StandardOnly;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut setup_witness: Option<(u64, std::sync::Arc<crate::setup_health_peer::OwnerRoute>, bool)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut next_setup_witness = 0u64;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut setup_reply: Option<(u64, crate::wizard::view_setup::Reply)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut scoped_input: Option<crate::view_input::Job> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut input_monitor_check: Option<crate::view_input::MonitorDiscovery> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut input_monitors: Option<(crate::view_input::MonitorCatalog, crate::view_process::FocusProof, u64)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut input_assignment: Option<crate::view_input::PendingAssignment> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut input_settlement: Option<(crate::view_settings::Request, crate::view_input::Outcome, crate::shortcuts::MonitorReceipt)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut input_catalog: Option<(crate::view_input::InputCatalog, crate::view_process::FocusProof, u64, u8)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut scoped_input_reply: Option<(u64, crate::view_input::Reply)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut quick_reply: Option<(u64, super::quick_access::LifecycleReply)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut range_blip = super::range_blip::Tracker::default();
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut range_scope = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut screen_discovery: Option<(crate::view_settings::Request, crate::view_process::FocusProof, u64,
        crate::view_oled_rules::ScreenDiscovery)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut screen_labels: Option<crate::view_oled_rules::ScreenLabels> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut oled_override_selection: Option<crate::view_oled_rules::OverrideSelection> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut oled_override_reply: Option<(u64, crate::view_oled_rules::CatalogStatus)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut screen_catalog: Option<(crate::view_oled_rules::ScreenCatalog, crate::view_process::FocusProof, u64, [u8; 32])> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut screen_status: Option<(u64, crate::view_oled_rules::CatalogStatus)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut pending_apps: Option<(crate::view_settings::Request, crate::view_process::FocusProof,
        crate::view_oled_rules::Discovery)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut app_catalog: Option<(crate::view_oled_rules::Catalog, crate::view_process::FocusProof, [u8;32], Instant)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut app_capture: Option<crate::view_oled_rules::AppCapture> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut app_catalog_status: Option<(u64, crate::view_oled_rules::CatalogStatus)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut pending_settings: Option<(crate::view_settings::Request, crate::view_process::FocusProof, u64,
        u64, super::display_scan::ScopedSettingsSave)> = None;
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let mut startup = super::startup_registration::Startup::default();
    #[cfg(all(any(debug_assertions, pressense_transient), not(test), feature = "developer-webhooks-transport"))]
    let mut developer = super::developer_owner_pane::remote::Remote::default();
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let experimental = !_regular_only && std::env::var_os("PRESSENSE_EXPERIMENT_READONLY_VIEW").as_deref() == Some(std::ffi::OsStr::new("1"));
    #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
    let topology = experimental.then(TopologyWindow::open).flatten();
    loop {
        let remote_deadline = None;
        #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
        let mut remote_deadline = remote_deadline;
        #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
        let mut waiting_reap_release = false;
        #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
        if experimental {
            use crate::view_process::Readiness;
            if let Some(view) = &mut remote_view {
                match view.readiness(Instant::now()) {
                    Readiness::Pending(deadline) => remote_deadline = Some(deadline),
                    Readiness::Ready | Readiness::Disconnected if view.has_exited() => {
                        let mut app = state.model.borrow_mut();
                        match view.reaped_close(app.tray.is_some() && app.saved_prefs.tray) {
                            Err(until) => {
                                waiting_reap_release = true;
                                remote_deadline = Some(until);
                            }
                            Ok(super::no_tray_close::Gone::Reopen) if no_tray_retried => {
                                if app.split_stopped_fixture {
                                    return Err("The isolated transient Settings closed twice; ordinary Settings will not launch.".into());
                                }
                                remote_fallback = true;
                                if !app.closing {
                                    app.notice = "Settings closed twice unexpectedly. Opening standard Settings.".into();
                                    app.hidden = false;
                                }
                                remote_view.take();
                            }
                            Ok(follow) => {
                                no_tray_retried = follow == super::no_tray_close::Gone::Reopen;
                                app.follow_reaped_settings(follow, &state.owner_context);
                                remote_view.take();
                            }
                        }
                    }
                    Readiness::Ready => {}
                    Readiness::Disconnected => {
                        use crate::view_process::Disconnect;
                        match view.disconnected(Instant::now()) {
                            Disconnect::Exited => continue,
                            Disconnect::Wait(until) => remote_deadline = Some(until),
                            Disconnect::Force => view.cancel(),
                        }
                    }
                    Readiness::Failed if !view.has_exited() => { view.cancel(); }
                    Readiness::Failed => {
                        remote_view.take();
                        remote_fallback = true;
                        let mut app = state.model.borrow_mut();
                        if !app.closing {
                            app.notice = "The experimental Overview could not start. Opening standard Settings instead.".into();
                            app.hidden = false;
                        }
                    }
                }
            }
            let mut app = state.model.borrow_mut();
            if !remote_fallback && !app.hidden && !app.closing {
                if let Some(view) = &remote_view {
                    view.restore_window();
                } else {
                    match crate::view_process::ViewProcess::spawn(thread_id, WORKER_WAKE) {
                        Ok(process) => {
                            if let Readiness::Pending(deadline) = process.readiness(Instant::now()) {
                                remote_deadline = Some(deadline);
                            }
                            remote_view = Some(process);
                        }
                        Err(error) => {
                            remote_fallback = true;
                            app.notice = format!("Could not open the experimental Overview. Opening standard Settings: {error}");
                        }
                    }
                }
                if !remote_fallback { app.hidden = true; }
            }
        }
        #[cfg(all(pressense_transient, not(debug_assertions), not(test)))]
        if experimental && remote_fallback {
            let mut app = state.model.borrow_mut();
            if app.tray.is_none() {
                // The child owns presentation only. Never exit around the owner's
                // canonical transport, display and OLED restore barriers.
                if !failed_view_quit {
                    failed_view_quit = true;
                    queue_failed_renderer_quit(&app);
                }
            } else {
                app.notice = "Settings could not open. Use Open PresSense from the tray to retry.".into();
            }
            app.hidden = true;
            // No resident WGL fallback. An explicit later tray Open retries.
            remote_fallback = false;
        }
        #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
        let mut startup_blocks_standard = super::startup_registration::busy() || { let app = state.model.borrow(); app.wake_writer.busy() || app.model_removal.busy() || app.sleep_writer.busy() };
        #[cfg(not(all(any(debug_assertions, pressense_transient), not(test))))]
        let startup_blocks_standard = false;
        if !state.model.borrow().hidden && !startup_blocks_standard {
            #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
            if state.model.borrow().split_stopped_fixture {
                return Err("The isolated transient view failed to start; ordinary Settings will not launch.".into());
            }
            #[cfg(any(debug_assertions, pressense_transient))]
            {
                // The ordinary renderer may run its own blocking event loop.
                // Revoke before entering it; the shared owner update consumes
                // any subsequent worker wake and keeps quarantine discoverable.
                let mut app = state.model.borrow_mut();
                let _ = app.setup_health.retire_without_view();
            }
            let view = state.clone();
            state.closing_view.set(false);
            let result = eframe::run_native(title, builder.take().unwrap_or_else(|| view_options.clone()), Box::new(move |cc| {
                let mut app = view.model.borrow_mut();
                app.bind_root(cc);
                app.applied_appearance = app.appearance.resolve(cc.egui_ctx.system_theme().or(Some(view.theme.get())));
                theme(&cc.egui_ctx, app.applied_appearance);
                app.set_banner_style(&cc.egui_ctx);
                *view.window_context.borrow_mut() = Some(cc.egui_ctx.clone());
                Ok(Box::new(View(view.clone())))
            }));
            #[cfg(any(debug_assertions, pressense_transient))]
            if result.is_ok() {
                if let Some(probe) = &state.model.borrow().tray_probe {
                    probe.renderer_sessions_closed.fetch_add(1, std::sync::atomic::Ordering::Release);
                }
            }
            route.clear_root();
            state.window_context.borrow_mut().take();
            state.model.borrow_mut().reset_view_review();
            state.theme.set(system_theme());
            if let Err(error) = result {
                let mut app = state.model.borrow_mut();
                if app.tray.is_none() { return Err(error.to_string()); }
                probe_trace("resident view launch failed");
                app.notice = format!("PresSense could not open the settings window: {error}");
                app.hidden = true;
            } else if !state.closing_view.get() || state.model.borrow().closing {
                return Ok(());
            }
        }
        if !state.handle_messages() {
            if !state.model.borrow().closing {
                let mut app = state.model.borrow_mut();
                app.closing = true;
                app.restore();
            }
        }
        #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
        {
            // Do not manufacture owner/view focus; only the data subscription
            // consumes this independently verified child focus scope.
            if let Some(view) = &remote_view { view.rearm_foreground_wake(); }
            let mut app = state.model.borrow_mut();
            app.split_overview_scope = if app.hidden && !app.closing {
                remote_view.as_ref().and_then(crate::view_process::ViewProcess::foreground_scope)
            } else { None };
        }
        #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
        let previous_exit = state.model.borrow().split_exit_epoch;
        state.update_dormant();
        #[cfg(all(pressense_transient, not(debug_assertions), not(test)))]
        if failed_view_quit {
            let mut app = state.model.borrow_mut();
            app.hidden = true;
            if !app.closing && !app.resident_exit_ready {
                // A guarded Quit can be denied. Keep ownership alive and make
                // recovery discoverable without persisting a tray preference
                // or autonomously respawning a crashing renderer.
                if app.tray.is_none() {
                    match crate::platform::Tray::open() {
                        Ok(tray) => {
                            app.tray = Some(tray);
                            app.refresh_tray_inputs();
                            app.refresh_tray();
                        }
                        Err(error) => eprintln!("PresSense Settings failed and Quit did not complete: {}. Recovery tray unavailable: {error}", app.notice),
                    }
                }
                failed_view_quit = false;
            }
        }
        #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
        if remote_view.is_none() {
            wake_offer = None;
            wake_result = None;
            let mut app = state.model.borrow_mut();
            if let Some((stamp, result)) = app.wake_writer.poll(None, || false) { app.settle_wake_writer(&stamp, result); }
            app.poll_model_removal(None, || false);
            app.poll_sleep_policy(None, || false);
            drop(app);
            if wake_prepare.as_ref().is_some_and(|entry| entry.1.poll().is_some()) { wake_prepare = None; }
            let mut app = state.model.borrow_mut();
            let _ = app.poll_split_tune(None, &state.owner_context, || false);
            let _ = app.setup_health.retire_without_view();
            let _ = app.poll_setup_save(false, || false);
            setup_binding = None;
            setup_witness = None;
            setup_check = crate::wizard::view_setup::CheckView::StandardOnly;
        }

        #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
        if let Some((request, outcome, receipt)) = &mut input_settlement {
            if let Some(status) = receipt.poll(Instant::now()) {
                let outcome = crate::view_input::settled_assignment(*outcome, status);
                let mut app = state.model.borrow_mut();
                app.observe_input_assignment(*request, outcome, true);
                crate::view_input::remember_reply(&mut scoped_input_reply, request.generation, crate::view_input::Reply {
                    request: request.id, epoch: request.focus_epoch, outcome,
                });
                input_settlement = None;
            } else {
                let until = receipt.until();
                remote_deadline = Some(remote_deadline.map_or(until, |current| current.min(until)));
            }
        }
        #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
        if remote_view.is_none() {
            #[cfg(feature = "developer-webhooks-transport")]
            {
                let _ = developer.maintain(None, Instant::now());
            }
            if let Some(until) = startup.maintain(None, Instant::now()) {
                remote_deadline = Some(remote_deadline.map_or(until, |current| current.min(until)));
            }
            startup.poll(&mut state.model.borrow_mut(), Instant::now(), false, &state.owner_context);
            startup_blocks_standard = super::startup_registration::busy() || { let app = state.model.borrow(); app.wake_writer.busy() || app.model_removal.busy() || app.sleep_writer.busy() };
        }
        #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
        if let Some(view) = &mut remote_view {
            let mut app = state.model.borrow_mut();
            let exit_epoch = app.split_exit_epoch;
            view.take_close();
            if previous_exit != exit_epoch { view.revoke_theme(); }
            let can_save = app.hidden && !app.closing && app.appearance_close.is_none() && view.accepts_theme();
            let wake_can_review = can_save && view.close_allows_new_work();
            let new_work = wake_can_review && !app.wake_writer.busy() && !app.wake_writer.uncertain()
                && !app.model_removal.busy() && !app.model_removal.uncertain()
                && !app.sleep_writer.busy() && !app.sleep_writer.uncertain();
            #[cfg(feature = "developer-webhooks-transport")]
            let developer_scope = (new_work && !app.split_stopped_fixture && !app.input_demo
                && !app.closing).then(|| view.developer_scope()).flatten();
            #[cfg(feature = "developer-webhooks-transport")]
            {
                let current = developer_scope.as_ref().map(|(scope, _)| *scope);
                let _ = developer.maintain(current, Instant::now());
                if let Some(request) = view.take_developer() {
                    if let Some((scope, guard)) = developer_scope.as_ref().filter(|(scope, _)| *scope == request.scope) {
                        let _ = scope;
                        let paths = app.paths.clone();
                        let events = app.developer_events.clone();
                        developer.dispatch(request, &paths, &events, Instant::now(),
                            guard.clone(), state.owner_context.clone(), || {
                                if let Some(live) = app.live.as_mut() { live.disable_developer_for_config_save(); }
                            });
                    }
                }
                if let Some(until) = developer.maintain(current, Instant::now()) {
                    remote_deadline = Some(remote_deadline.map_or(until, |current| current.min(until)));
                }
            }
            let startup_scope = (new_work && !app.split_stopped_fixture && !app.input_demo &&
                !app.paths.portable && pending_settings.is_none()).then(|| {
                let focus = view.theme_focus_proof(view.foreground_scope()?)?;
                let page = view.startup_page_ticket(focus)?;
                Some(super::startup_registration::Scope { focus, page, exit: exit_epoch,
                    topology: topology.as_ref()?.epoch(),
                    revision: app.scoped_revision(crate::view_settings::Revision::Preferences),
                    profile: app.view_profile_revision() })
            }).flatten();
            let _ = startup.maintain(startup_scope, Instant::now());
            startup.poll(&mut app, Instant::now(), startup_scope.is_some_and(|scope|
                view.startup_page_ticket(scope.focus) == Some(scope.page) &&
                topology.as_ref().is_some_and(|window| window.epoch() == scope.topology)),
                &state.owner_context);
            if let Some(until) = startup.maintain(startup_scope, Instant::now()) {
                remote_deadline = Some(remote_deadline.map_or(until, |current| current.min(until)));
            }
            let tune_pane_scope = wake_can_review.then(|| {
                let focus = view.theme_focus_proof(view.foreground_scope()?)?;
                let page = view.tune_page_ticket(focus)?;
                Some(crate::view_tune_connection::Scope {
                    focus, page, exit: exit_epoch, topology: topology.as_ref()?.epoch(),
                    profile: app.view_profile_revision(),
                })
            }).flatten();
            let removal_guard = tune_pane_scope.and_then(|scope| view.tune_page_guard(scope.focus, scope.page));
            if let Some(until) = app.poll_model_removal(tune_pane_scope, || {
                pending_settings.is_none()
                    && tune_pane_scope.is_some_and(|scope| unsafe { ps_view_topology_epoch() } == scope.topology)
                    && removal_guard.as_ref().is_some_and(|guard| guard())
            }) {
                remote_deadline = Some(remote_deadline.map_or(until, |previous| previous.min(until)));
            }
            let tune_connection_scope = tune_pane_scope.filter(|_| new_work);
            let tune_native_gate = tune_connection_scope.and_then(|scope| view.tune_page_guard(scope.focus, scope.page));
            if let Some(until) = app.poll_split_tune(tune_connection_scope, &state.owner_context,
                || tune_native_gate.as_ref().is_some_and(|guard| guard())) {
                remote_deadline = Some(remote_deadline.map_or(until, |previous| previous.min(until)));
            }

            if scoped_preview.as_ref().is_some_and(|lease| {
                !can_save || !lease.valid(exit_epoch, |proof| view.theme_focus_still_valid(proof))
                    || app.live.as_ref().and_then(|live| live.alerts.as_ref()).is_none_or(|worker| worker.scoped_preview_active() == Some(false))
            }) {
                scoped_preview.take();
            }
            if let Some(request) = view.take_preview_cancel() {
                let accepted = view.theme_focus_proof((request.generation, request.focus_epoch))
                    .filter(|proof| view.theme_focus_still_valid(*proof))
                    .is_some_and(|proof| crate::view_process::PreviewLease::cancel_for(&mut scoped_preview, proof));
                if accepted { view.record_preview_cancel(request); }
                view.preview_replied(request, accepted.then_some(false));
            }
            if saver_offer.as_ref().is_some_and(|(_, proof, revision, until)| {
                !can_save || *revision != app.view_profile_revision() || Instant::now() >= *until
                    || !app.stopped_saver_ready() || !view.theme_focus_still_valid(*proof)
            }) { saver_offer = None; }
            if let Some((request, proof, original_exit, revision, job)) = &pending_display {
                let current = can_save && exit_epoch == *original_exit && view.theme_focus_still_valid(*proof);
                if let Some(reading) = if current { job.result().map(Some) } else { Some(None) } {
                    if current && *revision == app.view_profile_revision() && app.stopped_saver_ready()
                        && reading.is_some_and(|result| result.outputs.is_some_and(|count| count > 0)
                            && result.saver.is_some_and(super::settings_view::SaverReading::configured)) {
                        saver_offer = Some((request.id, *proof, *revision, Instant::now() + Duration::from_secs(30)));
                    }
                    super::settings_view::remember_display_read(&mut display_reply, request.generation, super::settings_view::DisplayReadReply {
                        request: request.id, epoch: request.focus_epoch, reading,
                    });
                    pending_display = None;
                }
            }
            if let Some((_, _, _, until)) = saver_offer {
                remote_deadline = Some(remote_deadline.map_or(until, |previous| previous.min(until)));
            }
            if let Some((request, proof, revision, job)) = &pending_effect {
                let current = new_work && app.view_profile_revision() == *revision
                    && view.theme_focus_still_valid(*proof);
                if !current {
                    view.effect_replied(*request, None);
                    pending_effect = None;
                } else if let Some(result) = job.poll() {
                    view.effect_replied(*request, result);
                    pending_effect = None;
                }
            }
            if let Some((request, proof, job)) = &pending_camera {
                let current = new_work && app.camera_selection_ready()
                    && app.view_profile_revision() == request.expected_revision && view.theme_focus_still_valid(*proof);
                let completed = if current { job.poll() } else { Some(None) };
                if let Some(cameras) = completed {
                    camera_listing = cameras.and_then(|devices| crate::view_camera::Listing::from_owner(
                        request.generation, request.focus_epoch, request.id, request.expected_revision,
                        devices, app.profile.value("camera_device"))).map(|listing| (listing, *proof, Instant::now() + Duration::from_secs(45)));
                    camera_status = Some((request.generation, crate::view_camera::DiscoveryStatus {
                        request: request.id, epoch: request.focus_epoch, success: camera_listing.is_some(),
                    }));
                    pending_camera = None;
                }
            }
            if let Some((listing, proof, until)) = camera_listing.as_ref() {
                let current = new_work && app.camera_selection_ready() && view.theme_focus_still_valid(*proof)
                    && Instant::now() < *until
                    && view.foreground_scope().is_some_and(|scope| listing.is_current(scope, app.view_profile_revision()));
                if current {
                    remote_deadline = Some(remote_deadline.map_or(*until, |previous| previous.min(*until)));
                } else { camera_listing = None; }
            }
            if let Some((request, proof, started_exit, listing_until, test)) = &camera_test {
                let current = can_save && exit_epoch == *started_exit && Instant::now() < *listing_until
                    && app.camera_selection_ready() && request.expected_revision == app.view_profile_revision()
                    && view.theme_focus_still_valid(*proof)
                    && match request.edit {
                        crate::view_settings::Edit::VerifyCamera(intent) => camera_listing.as_ref().is_some_and(
                            |(listing, admitted, until)| *admitted == *proof && *until == *listing_until && listing.verifies_saved(
                                (request.generation, request.focus_epoch), request.expected_revision, intent,
                                app.profile.value("camera_device"),
                            )),
                        _ => false,
                    };
                test.allow_resume(current);
                let completed = if current { test.poll() } else { Some(None) };
                if let Some(result) = completed {
                    let result = result.unwrap_or(if current { crate::view_camera::TestOutcome::TimedOut }
                        else { crate::view_camera::TestOutcome::Unavailable });
                    if let crate::view_settings::Edit::VerifyCamera(verify) = request.edit {
                        camera_test_reply = Some((request.generation, crate::view_camera::TestReply {
                            request: request.id, epoch: request.focus_epoch, listing: verify.listing,
                            revision: request.expected_revision, result,
                        }));
                    }
                    camera_test = None;
                }
            }
            if let Some(job) = &input_monitor_check {
                use crate::view_input::{MonitorCatalog, Outcome, Reply};
                let current = new_work && Instant::now() < job.until && app.passive_input_read_ready()
                    && topology.as_ref().map(TopologyWindow::epoch) == Some(job.topology_epoch)
                    && app.input_epoch == job.input_epoch && app.input_draft == app.input_targets
                    && view.theme_focus_still_valid(job.foreground);
                let result = match job.result.try_recv() {
                    Ok(paths) if current => Some(paths),
                    Ok(_) | Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(None),
                    Err(std::sync::mpsc::TryRecvError::Empty) if !current => Some(None),
                    Err(std::sync::mpsc::TryRecvError::Empty) => None,
                };
                if let Some(result) = result {
                    input_monitors = result.and_then(|paths| MonitorCatalog::from_read(job.request.id,
                        app.input_epoch, &app.input_targets, &paths, Instant::now()))
                        .map(|catalog| (catalog, job.foreground, job.topology_epoch));
                    crate::view_input::remember_reply(&mut scoped_input_reply, job.request.generation, Reply {
                        request: job.request.id, epoch: job.request.focus_epoch,
                        outcome: if input_monitors.is_some() { Outcome::MonitorsFound } else { Outcome::MonitorsNotFound },
                    });
                    input_monitor_check = None;
                } else {
                    remote_deadline = Some(remote_deadline.map_or(job.until, |current| current.min(job.until)));
                }
            }
            if let Some((catalog, proof, epoch)) = &input_monitors {
                if new_work && app.passive_input_read_ready() && topology.as_ref().map(TopologyWindow::epoch) == Some(*epoch)
                    && view.theme_focus_still_valid(*proof) && catalog.matches(app.input_epoch, &app.input_targets, Instant::now())
                {
                    let until = catalog.expires();
                    remote_deadline = Some(remote_deadline.map_or(until, |current| current.min(until)));
                } else { input_monitors = None; }
            }
            if let Some(job) = &mut scoped_input {
                let scope_live = can_save && exit_epoch == job.exit_epoch
                    && topology.as_ref().map(TopologyWindow::epoch) == Some(job.topology_epoch)
                    && app.scoped_input_still_matches(&job.scope, job.read_only)
                    && view.theme_focus_still_valid(job.foreground);
                let running = if job.read_only { crate::view_input::passive_read_active() } else { app.input_task.is_some() };
                let valid = scope_live && Instant::now() < job.until && running;
                if !valid { job.stop.store(true, std::sync::atomic::Ordering::Release); }
                if let Ok(receipt) = job.checkpoint.try_recv() {
                    if !job.receipt_granted && receipt.try_send(valid).is_ok() && valid {
                        job.receipt_granted = true;
                    }
                }
                use crate::view_input::{JobResult, Outcome};
                let denied = if job.read_only { Outcome::InputReadUnavailable } else { Outcome::NotLaunched };
                let terminal = match job.result.try_recv() {
                    Ok(JobResult::Switch(outcome)) => Some(outcome),
                    Ok(JobResult::Read(catalog)) => {
                        input_catalog = catalog.filter(|catalog| scope_live
                            && catalog.available_for(app.input_epoch, &app.input_targets, Instant::now()))
                            .map(|catalog| (catalog, job.foreground, job.topology_epoch, job.scope.select.slot));
                        Some(if input_catalog.is_some() { Outcome::InputsRead } else { denied })
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(if job.read_only { denied }
                        else { Outcome::from_worker(job.launched.load(std::sync::atomic::Ordering::Acquire), false) }),
                    Err(std::sync::mpsc::TryRecvError::Empty) if !valid && !job.receipt_granted => Some(denied),
                    Err(std::sync::mpsc::TryRecvError::Empty) => None,
                };
                if let Some(outcome) = terminal {
                    crate::view_input::remember_reply(&mut scoped_input_reply, job.request.generation, crate::view_input::Reply {
                        request: job.request.id, epoch: job.request.focus_epoch,
                        outcome,
                    });
                    scoped_input = None;
                } else if !job.receipt_granted {
                    remote_deadline = Some(remote_deadline.map_or(job.until, |until| until.min(job.until)));
                }
            }
            if new_work && scoped_input.is_none() && input_assignment.is_none() && input_settlement.is_none() && pending_settings.is_none() {
                if let Some(until) = app.scoped_input_cooldown(Instant::now()) {
                    remote_deadline = Some(remote_deadline.map_or(until, |current| current.min(until)));
                }
            }
            if let Some(job) = &mut input_assignment {
                use crate::view_input::Outcome;
                let eligible = can_save && exit_epoch == job.exit_epoch && Instant::now() < job.until
                    && topology.as_ref().map(TopologyWindow::epoch) == Some(job.topology_epoch)
                    && app.scoped_input_assignment_ready() && view.theme_focus_still_valid(job.foreground);
                if !eligible { job.stop.store(true, std::sync::atomic::Ordering::Release); }
                let mut finished = false;
                let mut outcome = None;
                let stage = match job.staged.try_recv() {
                    Ok(result) => Some(result),
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(Outcome::InputNotSaved)),
                    Err(std::sync::mpsc::TryRecvError::Empty) => None,
                };
                if let Some(stage) = stage {
                    let (result, receipt) = match (stage, app.input_epoch.checked_add(1)) {
                        (Ok(staged), Some(next)) => {
                            let baseline = app.input_targets.clone();
                            let keys = app.active_keys.clone();
                            let actor = app.registered_keys.as_ref().map(crate::shortcuts::Shortcuts::registrar_id);
                            let result = staged.file.commit_reserved(app.input_epoch, &baseline, &keys, actor,
                                &staged.plan, staged.reservation, || {
                                    eligible && !job.reported && Instant::now() < job.until
                                        && view.theme_focus_still_valid(job.foreground)
                                        && topology.as_ref().map(TopologyWindow::epoch) == Some(job.topology_epoch)
                                }, |configured| app.apply_scoped_input_assignment(configured, next));
                            if result.0 == Outcome::InputWriteUnknown { app.quarantine_scoped_input_routes(next); }
                            result
                        }
                        (Err(reason), _) => (reason, None),
                        _ => (Outcome::InputNotSaved, None),
                    };
                    if let Some(receipt) = receipt {
                        let until = receipt.until();
                        remote_deadline = Some(remote_deadline.map_or(until, |current| current.min(until)));
                        input_settlement = Some((job.request, result, receipt));
                        finished = true;
                    } else {
                        outcome = Some(result);
                        finished = true;
                    }
                } else if !eligible && !job.reported {
                    outcome = Some(if job.possibly_reserved.load(std::sync::atomic::Ordering::Acquire) {
                        Outcome::InputNotSavedKeysUnavailable
                    } else { Outcome::InputNotSaved });
                } else if !job.reported {
                    remote_deadline = job.arm_deadline(remote_deadline);
                }
                if let Some(outcome) = outcome {
                    app.observe_input_assignment(job.request, outcome, finished);
                }
                if let Some(outcome) = outcome.filter(|_| !job.reported) {
                    job.reported = true;
                    crate::view_input::remember_reply(&mut scoped_input_reply, job.request.generation, crate::view_input::Reply {
                        request: job.request.id, epoch: job.request.focus_epoch, outcome,
                    });
                }
                if finished { input_assignment = None; }
            }
            if let Some((catalog, proof, epoch, _)) = &input_catalog {
                if new_work && topology.as_ref().map(TopologyWindow::epoch) == Some(*epoch)
                    && view.theme_focus_still_valid(*proof)
                    && catalog.available_for(app.input_epoch, &app.input_targets, Instant::now())
                {
                    let until = catalog.expires();
                    remote_deadline = Some(remote_deadline.map_or(until, |current| current.min(until)));
                } else { input_catalog = None; }
            }
            use crate::wizard::view_setup as setup_wire;
            let setup_scope = view.foreground_scope();
            let setup_proof = setup_scope.and_then(|scope| view.theme_focus_proof(scope)).filter(|_| new_work);
            if new_work && setup_proof.is_none() {
                if let Some(ready) = setup_scope.and_then(|scope| view.focus_ready_at(scope)) {
                    // The proof clock can cross the dwell cutoff between
                    // these two reads. Keep an elapsed deadline: the wait
                    // saturates to one immediate owner turn, not a poll.
                    remote_deadline = Some(remote_deadline.map_or(ready, |current| current.min(ready)));
                }
            }
            use crate::view_wake_route::{PrepareStatus, SavedStatus};
            let sleep_pane = setup_scope.and_then(|scope| view.theme_focus_proof(scope))
                .filter(|_| wake_can_review && pending_settings.is_none() && scoped_input.is_none()
                    && input_assignment.is_none() && input_settlement.is_none())
                .and_then(|focus| Some((focus, view.wake_page_ticket(focus)?, topology.as_ref()?.epoch())));
            let sleep_scope = sleep_pane.and_then(|(focus, pane, epoch)| app.prospective_sleep_scope(focus, pane, epoch));
            if let Some(until) = app.poll_sleep_policy(sleep_scope, || sleep_pane.is_some_and(|(focus, pane, epoch)|
                view.wake_page_ticket(focus) == Some(pane) && unsafe { ps_view_topology_epoch() } == epoch)) {
                remote_deadline = Some(remote_deadline.map_or(until, |previous| previous.min(until)));
            }
            let wake_available = !app.sleep_writer.busy() && !app.sleep_writer.uncertain()
                && !app.model_removal.busy() && !app.model_removal.uncertain()
                && app.stopped_saver_ready() && pending_settings.is_none()
                && !super::startup_registration::busy() && !app.setup_owns_usb() && !app.exact_tune_owns_usb()
                && app.general_view_state().wake_route == SavedStatus::NoSavedConfirmation;
            let wake_scope = setup_scope.and_then(|scope| view.theme_focus_proof(scope))
                .filter(|_| wake_can_review && (wake_available || app.wake_writer.busy())
                    && app.live.is_none() && !app.setup_owns_usb() && !app.exact_tune_owns_usb()
                    && app.prefs == app.saved_prefs
                    && app.profile_source.as_deref() == Some(app.profile.0.as_str()))
                .zip(topology.as_ref().map(TopologyWindow::epoch))
                .and_then(|(proof, epoch)| {
                    let (profile, prefs) = crate::view_wake_route::ReadScope::revisions(
                        app.profile_source.as_deref()?, &app.saved_prefs);
                    Some(crate::view_wake_route::ReadScope {
                        focus: proof, pane: view.wake_page_ticket(proof)?, exit: exit_epoch, topology: epoch, profile, prefs,
                        witness: app.setup_saved_source.as_ref()?.connection_witness(),
                    })
                });
            if let Some((stamp, task)) = &wake_prepare {
                if let Some(ready) = task.poll() {
                    if wake_scope.as_ref() == Some(stamp) && wake_available {
                        wake_result = Some((stamp.clone(), ready.is_some()));
                        wake_offer = ready.and_then(|evidence| {
                            next_wake_ticket = next_wake_ticket.checked_add(1)?;
                            crate::view_wake_route::PreparedReceipt::new(evidence, next_wake_ticket, Instant::now())
                        });
                    }
                    wake_prepare = None;
                } else if wake_scope.as_ref() == Some(stamp) {
                    if Instant::now() < task.until {
                        remote_deadline = Some(remote_deadline.map_or(task.until, |prior| prior.min(task.until)));
                    } else {
                        wake_result = Some((stamp.clone(), false));
                    }
                }
            }
            if wake_result.as_ref().is_some_and(|(stamp, _)| wake_scope.as_ref() != Some(stamp)) { wake_result = None; }
            if let Some(offer) = &wake_offer {
                if wake_scope.as_ref().and_then(|stamp| offer.ticket(stamp, Instant::now())).is_none() {
                    wake_offer = None;
                    wake_result = None;
                } else {
                    let until = offer.deadline();
                    remote_deadline = Some(remote_deadline.map_or(until, |prior| prior.min(until)));
                }
            }
            let allowed = wake_scope.as_ref().is_some_and(|stamp| view.wake_page_ticket(stamp.focus) == Some(stamp.pane)
                && view.close_allows_new_work() && view.accepts_theme());
            if let Some((stamp, result)) = app.wake_writer.poll(wake_scope.as_ref(), || allowed) {
                let rejected = result.is_err();
                app.settle_wake_writer(&stamp, result);
                if rejected { wake_result = wake_scope.clone().map(|stamp| (stamp, false)); }
            }
            if let Some(until) = app.wake_writer.deadline() {
                remote_deadline = Some(remote_deadline.map_or(until, |prior| prior.min(until)));
            }
            let setup_revision = setup_proof.map(|_| app.scoped_revision(crate::view_settings::Revision::Preferences));
            let mut setup_projection = if let Some((admitted, listing)) = &mut setup_listing {
                (Some(*admitted) == setup_proof).then(|| {
                    let scope = setup_scope?;
                    listing.project(scope, setup_revision?, &app.wizard, &app.ports)
                }).flatten()
            } else { None };
            if setup_projection.is_none() {
                setup_listing = setup_proof.zip(setup_scope).and_then(|(proof, scope)| {
                    setup_listing_id = setup_listing_id.checked_add(1)?;
                    let revision = setup_revision?;
                    let mut listing = setup_wire::Listing::from_owner(scope, setup_listing_id, revision, &app.wizard, &app.ports)?;
                    setup_projection = listing.project(scope, revision, &app.wizard, &app.ports);
                    Some((proof, listing))
                });
            }
            let screen_ready = new_work && app.scoped_oled_rules_ready();
            let screen_revision = app.scoped_revision(crate::view_settings::Revision::Protection);
            let screen_topology = topology.as_ref().map(TopologyWindow::epoch);
            if let Some((request, proof, epoch, job)) = &screen_discovery {
                let valid = screen_ready && screen_revision == request.expected_revision
                    && screen_topology == Some(*epoch) && view.theme_focus_still_valid(*proof);
                if let Some(reading) = if valid { job.poll() } else { Some(None) } {
                    screen_catalog = reading.as_ref().and_then(|items| crate::view_oled_rules::ScreenCatalog::from_read(
                        request.id, items, &app.oled.settings, Instant::now()))
                        .map(|catalog| (catalog, *proof, *epoch, request.expected_revision));
                    screen_labels = reading.map(|readings| crate::view_oled_rules::ScreenLabels {
                        listing: request.id, topology: *epoch, focus: *proof, until: Instant::now() + Duration::from_secs(30), readings,
                    });
                    screen_status = Some((request.generation, crate::view_oled_rules::CatalogStatus {
                        request: request.id, epoch: request.focus_epoch, success: screen_catalog.is_some(), capture: false,
                    }));
                    screen_discovery = None;
                }
            }
            if let Some(labels) = &screen_labels {
                if screen_topology != Some(labels.topology) || Instant::now() >= labels.until
                    || !view.theme_focus_still_valid(labels.focus)
                {
                    screen_labels = None;
                } else {
                    remote_deadline = Some(remote_deadline.map_or(labels.until, |previous| previous.min(labels.until)));
                }
            }
            if let Some((catalog, proof, epoch, revision)) = &screen_catalog {
                let until = catalog.expires();
                if screen_ready && screen_revision == *revision && screen_topology == Some(*epoch)
                    && Instant::now() < until && view.theme_focus_still_valid(*proof)
                {
                    remote_deadline = Some(remote_deadline.map_or(until, |current| current.min(until)));
                } else {
                    screen_catalog = None;
                }
            }
            use crate::tuning::view_tune as tune_wire;
            use crate::setup_health_peer::{OwnerStatus as SetupStatus, ReviewState};
            use setup_wire::CheckView;
            let setup_available = app.setup_serial_available();
            let setup_profile = app.view_profile_revision();
            let setup_current = setup_binding.is_some_and(|(saved_proof, quit, profile, selected)| {
                setup_available && Some(saved_proof) == setup_proof && quit == exit_epoch && profile == setup_profile
                    && setup_listing.as_mut().is_some_and(|(admitted, listing)| {
                        *admitted == saved_proof && setup_scope.zip(setup_revision).is_some_and(|(scope, revision)|
                            listing.selected_for_check(scope, revision, selected, &app.wizard, &app.ports).is_some())
                    })
            });
            let setup_save_result = if app.setup_save.is_some() {
                app.poll_setup_save(setup_current, || setup_proof.is_some_and(|proof|
                    view.theme_focus_still_valid(proof) && view.accepts_theme() && view.close_allows_new_work()))
            } else { None };
            if !setup_current {
                // Renderer loss or stale listing cannot retain an offer, even
                // if the separately retained owner worker is still draining.
                let had_binding = setup_binding.take().is_some();
                setup_witness = None;
                let retired = app.setup_health.retire_without_view() && app.setup_save.is_none();
                setup_check = setup_check.unavailable_scope(setup_available, retired, had_binding);
            } else if let Some(saved) = setup_save_result {
                setup_check = if saved.is_ok() { CheckView::Saved } else { CheckView::SaveNotConfirmed };
            } else if matches!(setup_check, CheckView::ReadyC3(_) | CheckView::ReadyS3(_))
                && setup_witness.as_ref().is_none_or(|(_, route, _)| !route.current(Instant::now()))
            {
                setup_check = if setup_witness.take().is_some_and(|(_, route, _)| Instant::now() >= route.deadline()) {
                    CheckView::ReviewExpired
                } else { CheckView::Unavailable };
            } else if matches!(setup_check, CheckView::Preparing | CheckView::Confirm(_) | CheckView::RetiringPreparationExpired) {
                setup_check = match app.setup_health.poll_review(true, Instant::now()) {
                    ReviewState::Preparing => CheckView::Preparing,
                    ReviewState::Confirm(id) => CheckView::Confirm(id),
                    ReviewState::Expired if app.setup_health.busy() => CheckView::RetiringPreparationExpired,
                    ReviewState::Idle if setup_check == CheckView::RetiringPreparationExpired => {
                        if app.setup_health.busy() { CheckView::RetiringPreparationExpired } else { CheckView::ReviewExpired }
                    }
                    ReviewState::Expired => CheckView::ReviewExpired,
                    ReviewState::Rejected | ReviewState::Idle => CheckView::Unavailable,
                };
            } else if matches!(setup_check, CheckView::Checking | CheckView::Retiring | CheckView::RetiringExpired) {
                let proof = setup_proof;
                setup_check = match app.setup_health.poll_check(true, || proof.is_some_and(|proof|
                    view.theme_focus_still_valid(proof) && view.accepts_theme() && view.close_allows_new_work())) {
                    SetupStatus::Pending if setup_check == CheckView::RetiringExpired && !app.setup_health.busy() => CheckView::ReviewExpired,
                    SetupStatus::Pending if setup_check == CheckView::Retiring && !app.setup_health.busy() => CheckView::Unavailable,
                    SetupStatus::Pending => setup_check,
                    SetupStatus::Ready { board, route, alpha13 } => {
                        if let Some(id) = next_setup_witness.checked_add(1) {
                            next_setup_witness = id;
                            setup_witness = Some((id, route, alpha13));
                            match board {
                                crate::firmware::Board::C3 => CheckView::ReadyC3(id),
                                crate::firmware::Board::S3 => CheckView::ReadyS3(id),
                            }
                        } else { CheckView::Unavailable }
                    }
                    SetupStatus::Unready(3) => CheckView::NoFreshRadar,
                    SetupStatus::Unready(5) => CheckView::FirmwareMismatch,
                    SetupStatus::Unready(6) => CheckView::RadarWaiting,
                    SetupStatus::Unready(7) => CheckView::BoardMismatch,
                    SetupStatus::Expired => if app.setup_health.busy() { CheckView::RetiringExpired } else { CheckView::ReviewExpired },
                    SetupStatus::Quarantined if app.setup_health.busy() => CheckView::Retiring,
                    SetupStatus::Denied | SetupStatus::Quarantined | SetupStatus::Unready(_) => CheckView::Unavailable,
                };
            }
            let tune_scope = setup_proof.zip(setup_scope).map(|(proof, (generation, focus))| {
                (proof, tune_wire::Scope { generation, focus, settings_revision: app.view_profile_revision() })
            });
            let tune_summary = tune_scope.map(|_| app.scoped_tune_summary());
            let legacy_draft = tune_scope.and_then(|_| app.tuning.draft.clone());
            if let Some((_, scope)) = tune_scope {
                if tune_seed.as_ref().is_none_or(|(last, _)| *last != scope.settings_revision) {
                    let saved = app.profile_source.as_deref().unwrap_or(super::DEFAULT_PROFILE);
                    tune_seed = Some((scope.settings_revision, crate::tuning_model::Draft::load(saved)));
                }
            } else { tune_seed = None; }
            let tune_owner = tune_seed.as_ref().map(|(_, seed)| tune_wire::OwnerDraft {
                saved: seed, legacy_draft: legacy_draft.as_ref(),
                read_only_evidence: if tune_summary.is_some_and(|summary| summary.recorded_holdout.is_some()) {
                    tune_wire::Evidence::RecordedIndependentHoldout
                } else { tune_wire::Evidence::Unavailable },
            });
            let mut tune_projection = if let Some((proof, scope)) = tune_scope {
                tune_draft.as_mut().filter(|(previous, _)| *previous == proof)
                    .and_then(|(_, current)| current.project(scope, tune_owner?))
            } else { None };
            if tune_projection.is_none() {
                tune_draft = tune_scope.zip(tune_owner).and_then(|((proof, scope), owner)| {
                    tune_draft_id = tune_draft_id.checked_add(1)?;
                    let mut current = tune_wire::Session::new(scope, tune_draft_id, owner)?;
                    tune_projection = current.project(scope, owner);
                    Some((proof, current))
                });
            }
            if let Some((request, proof, job)) = &pending_apps {
                let matches = new_work && app.scoped_oled_rules_ready()
                    && app.scoped_revision(crate::view_settings::Revision::Protection) == request.expected_revision
                    && view.theme_focus_still_valid(*proof);
                if let Some(discovery) = if matches { job.poll() } else { Some(None) } {
                    app_catalog = discovery.and_then(|items|
                        crate::view_oled_rules::Catalog::new(request.id, items, &app.oled.settings))
                        .map(|catalog| (catalog, *proof, request.expected_revision, Instant::now() + Duration::from_secs(45)));
                    app_catalog_status = Some((request.generation, crate::view_oled_rules::CatalogStatus {
                        request: request.id, epoch: request.focus_epoch, success: app_catalog.is_some(), capture: false,
                    }));
                    pending_apps = None;
                }
            }
            if let Some((_, proof, previous, until)) = app_catalog.as_ref() {
                let current = new_work && app.scoped_oled_rules_ready()
                    && Instant::now() < *until && view.theme_focus_still_valid(*proof)
                    && app.scoped_revision(crate::view_settings::Revision::Protection) == *previous;
                if current {
                    remote_deadline = Some(remote_deadline.map_or(*until, |current| current.min(*until)));
                } else { app_catalog = None; }
            }
            if let Some(capture) = &mut app_capture {
                let request = capture.request;
                let now = Instant::now();
                let current = new_work && now < capture.scope.deadline() && app.scoped_oled_rules_ready()
                    && app.scoped_revision(crate::view_settings::Revision::Protection) == request.expected_revision;
                if !current {
                    app_catalog_status = Some((request.generation, crate::view_oled_rules::CatalogStatus {
                        request: request.id, epoch: view.foreground_scope().map_or(request.focus_epoch, |(_, focus)| focus),
                        success: false, capture: true,
                    }));
                    app_capture = None;
                } else if let Some((generation, ticket)) = view.foreground_ticket() {
                    remote_deadline = Some(remote_deadline.map_or(capture.scope.deadline(), |current| current.min(capture.scope.deadline())));
                    if capture.waiting_for_application() && view.foreground_scope().is_none() {
                        if let Some(target) = view.external_foreground_target() {
                            capture.begin_read(target, generation, ticket, now, state.owner_context.clone());
                        }
                    }
                    capture.poll_read();
                    if let Some((actual_generation, focus)) = view.foreground_scope() {
                        if capture.scope.bind_after_refocus(actual_generation, focus, ticket, now) {
                            if let Some(fresh_proof) = view.theme_focus_proof((actual_generation, focus)) {
                                if let Some(candidate) = capture.take_candidate() {
                                    app_catalog = candidate.and_then(|items|
                                        crate::view_oled_rules::Catalog::new(request.id, items, &app.oled.settings))
                                        .map(|catalog| (catalog, fresh_proof, request.expected_revision, capture.scope.deadline()));
                                    app_catalog_status = Some((actual_generation, crate::view_oled_rules::CatalogStatus {
                                        request: request.id, epoch: focus, success: app_catalog.is_some(), capture: true,
                                    }));
                                    app_capture = None;
                                }
                            } else if let Some(ready) = view.focus_ready_at((actual_generation, focus)).filter(|ready| *ready > now) {
                                remote_deadline = Some(remote_deadline.map_or(ready, |current| current.min(ready)));
                            }
                        }
                    }
                }
            }
            let quick_quiet = new_work && pending_settings.is_none() && scoped_input.is_none()
                && input_assignment.is_none() && input_settlement.is_none();
            if let Some(request) = view.take_settings() {
                let proof = view.theme_focus_proof((request.generation, request.focus_epoch));
                let native_epoch = topology.as_ref().map(TopologyWindow::epoch);
                if let crate::view_settings::Edit::UpdateInformation(sequence, edit) = request.edit {
                    if new_work && !app.split_stopped_fixture && !app.input_demo && crate::owner::active() {
                        if let Some(guard) = proof.and_then(|proof| view.setup_health_guard(proof)) {
                            app.update_information.apply(edit, sequence, &state.owner_context, Some(guard));
                        }
                    }
                } else if let crate::view_settings::Edit::QuickAccess(intent) = request.edit {
                    use super::quick_access::{Intent, LifecycleReply};
                    let admissible = proof.zip(native_epoch).filter(|(proof, epoch)|
                        view.theme_focus_still_valid(*proof)
                            && app.quick_lifecycle(*epoch, quick_quiet).permits(request.expected_revision, intent));
                    match intent {
                        Intent::Quit => view.quick_quit(request, admissible.map(|(proof, _)| proof), || {
                            // Exact admitted Quit reserves close before the later Leaving.
                            app.display_start = None;
                            app.update_information.retire();
                            #[cfg(feature = "developer-webhooks-transport")]
                            app.revoke_developer_events();
                        }),
                        Intent::Hdr { generation: _, follow } => {
                            let admitted = admissible.and_then(|(proof, epoch)| {
                                let focused = view.setup_health_guard(proof)?;
                                let guard: crate::alerts::PreviewGuard = std::sync::Arc::new(move || focused()
                                    && unsafe { ps_view_topology_epoch() } == epoch && crate::owner::active());
                                Some(app.hdr_quick(&state.owner_context, follow, Some(guard)))
                            }).unwrap_or(false);
                            quick_reply = Some((request.generation, LifecycleReply {
                                request: request.id, epoch: request.focus_epoch, admitted,
                            }));
                        }
                        Intent::Monitoring(expected) => {
                            let admitted = admissible.and_then(|(proof, epoch)| {
                                let focused = view.setup_health_guard(proof)?;
                                let guard: crate::alerts::PreviewGuard = std::sync::Arc::new(move || focused()
                                    && unsafe { ps_view_topology_epoch() } == epoch && crate::owner::active());
                                Some(app.quick_monitor(&state.owner_context, expected, guard))
                            }).unwrap_or(false);
                            quick_reply = Some((request.generation, LifecycleReply {
                                request: request.id, epoch: request.focus_epoch, admitted,
                            }));
                        }
                    }
                } else if let crate::view_settings::Edit::Startup(edit) = request.edit {
                    let fresh: Option<crate::alerts::PreviewGuard> = startup_scope.and_then(|scope| {
                        if proof != Some(scope.focus) || native_epoch != Some(scope.topology) { return None; }
                        let view_guard = view.startup_page_guard(scope.focus, scope.page)?;
                        let guard: crate::alerts::PreviewGuard = std::sync::Arc::new(move || view_guard() &&
                            unsafe { ps_view_topology_epoch() } == scope.topology &&
                            crate::owner::active());
                        Some(guard)
                    });
                    startup.dispatch(&app, request, edit, Instant::now(), fresh, state.owner_context.clone());
                    if let Some(until) = startup.maintain(startup_scope, Instant::now()) {
                        remote_deadline = Some(remote_deadline.map_or(until, |current| current.min(until)));
                    }
                } else if let crate::view_settings::Edit::Preview(action) = request.edit {
                    use crate::view_settings::PreviewAction;
                    let mut accepted = None;
                    match action {
                        PreviewAction::Cancel => {} // Reserved reader mailbox handled above.
                        PreviewAction::Start => {
                            if let Some(proof) = proof.filter(|_| new_work && pending_settings.is_none()
                                && app.scoped_revision(crate::view_settings::Revision::Preferences) == request.expected_revision && app.scoped_settings_ready()
                                && scoped_preview.is_none() && view.allows_preview_start(request)) {
                                if let Some(worker) = app.live.as_ref().and_then(|live| live.alerts.as_ref()) {
                                    if let Some(native) = view.preview_guard(proof) {
                                        let lease = crate::view_process::PreviewLease::new(proof, exit_epoch);
                                        let deadline = Instant::now() + Duration::from_secs(5);
                                        if worker.preview_scoped(app.saved_prefs.notifications, deadline, lease.guard(native, deadline)) {
                                            scoped_preview = Some(lease);
                                            accepted = Some(true);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    view.preview_replied(request, accepted);
                } else if request.edit == crate::view_settings::Edit::DiscoverCameras {
                    let proof = proof.filter(|proof| new_work && !crate::view_camera::test_active() && pending_camera.is_none() && pending_settings.is_none()
                        && app.camera_selection_ready() && app.view_profile_revision() == request.expected_revision
                        && view.theme_focus_still_valid(*proof));
                    let job = proof.and_then(|proof| crate::view_camera::Discovery::launch(app.paths.agent.clone(),
                        state.owner_context.clone()).map(|worker| (proof, worker)));
                    if let Some((proof, worker)) = job {
                        camera_listing = None;
                        pending_camera = Some((request, proof, worker));
                    } else {
                        camera_status = Some((request.generation, crate::view_camera::DiscoveryStatus {
                            request: request.id, epoch: request.focus_epoch, success: false,
                        }));
                    }
                } else if let crate::view_settings::Edit::SelectCamera(select) = request.edit {
                    let proof = proof.filter(|proof| new_work && !crate::view_camera::test_active() && pending_camera.is_none() && pending_settings.is_none()
                        && view.theme_focus_still_valid(*proof));
                    let choice = camera_listing.as_ref().and_then(|(listing, admitted, until)| {
                        if proof != Some(*admitted) || Instant::now() >= *until { return None; }
                        listing.resolve((request.generation, request.focus_epoch), request.expected_revision, select, app.camera_selection_ready())
                    });
                    match (native_epoch, proof, choice) {
                        (Some(native_epoch), Some(proof), Some(id)) => {
                            match app.prepare_camera_selection(id, request.expected_revision, &state.owner_context) {
                                Ok(job) => pending_settings = Some((request, proof, exit_epoch, native_epoch, job)),
                                Err(error) => view.settings_result(request, Err(error)),
                            }
                        }
                        _ => view.settings_replied(request, None),
                    }
                } else if let crate::view_settings::Edit::VerifyCamera(verify) = request.edit {
                    let saved = app.profile.value("camera_device");
                    let authorized = proof.filter(|proof| new_work && pending_settings.is_none()
                        && pending_camera.is_none() && camera_test.is_none() && !crate::view_camera::test_active()
                        && app.camera_selection_ready()
                        && request.expected_revision == app.view_profile_revision()
                        && camera_listing.as_ref().is_some_and(|(listing, admitted, until)|
                            *admitted == *proof && Instant::now() < *until && listing.verifies_saved(
                                (request.generation, request.focus_epoch), request.expected_revision, verify, saved
                            )));
                    let work = authorized.zip(camera_listing.as_ref().map(|(_, _, until)| *until))
                        .and_then(|(proof, until)| view.preview_guard(proof).and_then(|foreground| {
                            let guard = std::sync::Arc::new(move || Instant::now() < until && foreground());
                            crate::view_camera::Verification::verify(app.paths.agent.clone(), saved.into(),
                                app.profile.number("camera_sleep_sensitivity"), app.profile.number("camera_wake_sensitivity"),
                                state.owner_context.clone(), guard).map(|test| (proof, until, test))
                        }));
                    if let Some((proof, until, test)) = work {
                        camera_test = Some((request, proof, exit_epoch, until, test));
                    } else {
                        camera_test_reply = Some((request.generation, crate::view_camera::TestReply {
                            request: request.id, epoch: request.focus_epoch, listing: verify.listing,
                            revision: request.expected_revision, result: crate::view_camera::TestOutcome::Unavailable,
                        }));
                    }
                } else if request.edit == crate::view_settings::Edit::EffectPreview {
                    let profile = app.view_profile_revision();
                    let saved_source = app.profile_source.as_deref().unwrap_or(super::DEFAULT_PROFILE);
                    let proof = proof.filter(|proof| new_work && pending_effect.is_none() && !app.input_demo
                        && saved_source == app.profile.0
                        && !app.split_stopped_fixture && profile == request.expected_revision
                        && view.theme_focus_still_valid(*proof));
                    let job = proof.and_then(|proof| crate::effect_preview::Job::new(
                        app.paths.agent.clone(), saved_source.into(),
                        crate::effect_preview::effective_fade(app.profile.number("fade_ms"),
                            app.profile.value("reduced_motion") == "true"), state.owner_context.clone()).map(|job| (proof, job)));
                    if let Some((proof, job)) = job { pending_effect = Some((request, proof, profile, job)); }
                    else { view.effect_replied(request, None); }
                } else if let crate::view_settings::Edit::SaveSystemSaver(check) = request.edit {
                    let admitted = proof.filter(|proof| new_work && pending_settings.is_none()
                        && pending_display.is_none() && view.theme_focus_still_valid(*proof)
                        && saver_offer.is_some_and(|(id, original, revision, until)| id == check
                            && original == *proof && revision == request.expected_revision && Instant::now() < until));
                    if let (Some(native_epoch), Some(proof)) = (native_epoch, admitted) {
                        match app.prepare_stopped_saver(request.expected_revision, &state.owner_context) {
                            Ok(job) => pending_settings = Some((request, proof, exit_epoch, native_epoch, job)),
                            Err(error) => view.settings_result(request, Err(error)),
                        }
                    } else { view.settings_replied(request, None); }
                } else if request.edit == crate::view_settings::Edit::OledCaptureApp {
                    let prepare = proof.filter(|proof| new_work && pending_apps.is_none() && app_capture.is_none()
                        && pending_settings.is_none() && app.scoped_oled_rules_ready() && view.theme_focus_still_valid(*proof)
                        && app.scoped_revision(crate::view_settings::Revision::Protection) == request.expected_revision);
                    let scope = prepare.and_then(|_| view.foreground_ticket().and_then(|(generation, ticket)|
                        crate::view_oled_rules::CaptureScope::begin(generation, request.focus_epoch, ticket, Instant::now())));
                    if let Some(scope) = scope {
                        let until = scope.deadline();
                        remote_deadline = Some(remote_deadline.map_or(until, |current| current.min(until)));
                        app_catalog = None;
                        app_capture = Some(crate::view_oled_rules::AppCapture::new(request, scope));
                    } else {
                        app_catalog_status = Some((request.generation, crate::view_oled_rules::CatalogStatus {
                            request: request.id, epoch: request.focus_epoch, success: false, capture: true,
                        }));
                    }
                } else if request.edit == crate::view_settings::Edit::OledDiscoverApps {
                    let admitted = proof.filter(|proof| new_work && pending_settings.is_none() && pending_apps.is_none()
                        && app_capture.is_none() && app.scoped_oled_rules_ready() && view.theme_focus_still_valid(*proof)
                        && app.scoped_revision(crate::view_settings::Revision::Protection) == request.expected_revision);
                    if let Some((proof, job)) = admitted.and_then(|proof| crate::view_oled_rules::Discovery::launch(
                        state.owner_context.clone()).map(|job| (proof, job))) {
                        app_catalog = None;
                        pending_apps = Some((request, proof, job));
                    } else {
                        app_catalog_status = Some((request.generation, crate::view_oled_rules::CatalogStatus {
                            request: request.id, epoch: request.focus_epoch, success: false, capture: false,
                        }));
                    }
                } else if let crate::view_settings::Edit::OledAdd(pick) = request.edit {
                    let admitted = proof.filter(|proof| new_work && pending_settings.is_none() && pending_apps.is_none()
                        && app_capture.is_none() && app.scoped_oled_rules_ready() && view.theme_focus_still_valid(*proof));
                    let candidate = app_catalog.as_ref().and_then(|(catalog, saved_proof, revision, until)| {
                        if admitted != Some(*saved_proof) || request.expected_revision != *revision
                            || Instant::now() >= *until { return None; }
                        catalog.resolve(pick)
                    });
                    if let (Some(native_epoch), Some(proof), Some(name)) = (native_epoch, admitted, candidate) {
                        match app.prepare_oled_rule_change(crate::view_oled_rules::RuleChange::Add(name),
                            request.expected_revision, &state.owner_context) {
                            Ok(job) => pending_settings = Some((request, proof, exit_epoch, native_epoch, job)),
                            Err(error) => view.settings_result(request, Err(error)),
                        }
                    } else { view.settings_replied(request, None); }
                } else if let crate::view_settings::Edit::TuneConnection(intent) = request.edit {
                    use crate::view_tune_connection::{Action, Scope};
                    let mut accepted = false;
                    let exact = tune_connection_scope.filter(|scope| Some(scope.focus) == proof && scope.accepts(intent));
                    if let Some(scope) = exact {
                        let proof = scope.focus;
                        match intent.action {
                            Action::Connect if pending_settings.is_none() => {
                                if let Some(guard) = view.tune_page_guard(proof, scope.page) {
                                    accepted = app.start_split_tune(request, scope, guard, &state.owner_context);
                                    if let Some(until) = app.split_tune.pending.as_ref().and_then(
                                        crate::view_tune_connection::Pending::quiet_deadline)
                                    {
                                        remote_deadline = Some(remote_deadline.map_or(until, |previous| previous.min(until)));
                                    }
                                }
                            }
                            Action::Disconnect => {
                                app.cancel_split_tune();
                                accepted = true;
                            }
                            Action::OfferRemoval | Action::ConfirmRemoval(_) if pending_settings.is_none()
                                && scoped_input.is_none() && input_assignment.is_none() && input_settlement.is_none()
                                && request.expected_revision == scope.profile
                                && tune_projection.as_ref().is_none_or(|draft| draft.local == draft.saved) => {
                                if let (Some(admitted), Some(guard)) = (app.removal_scope(scope), view.tune_page_guard(proof, scope.page)) {
                                    let current_topology = scope.topology;
                                    let guard = std::sync::Arc::new(move || guard()
                                        && unsafe { ps_view_topology_epoch() } == current_topology);
                                    let quiet = app.removal_quiet(guard());
                                    let now = Instant::now();
                                    if let Action::ConfirmRemoval(ticket) = intent.action {
                                        if let Some(approval) = app.model_removal_offer.take()
                                            .and_then(|offer| offer.confirm(ticket, admitted, quiet, true, now)) {
                                            let original = app.profile_source.clone().unwrap_or_default();
                                            if let Ok(task) = crate::view_remove_model::Task::start(approval, app.paths.clone(),
                                                original, app.saved_prefs.clone(), guard, state.owner_context.clone()) {
                                                accepted = app.model_removal.adopt(task).is_ok();
                                            }
                                        }
                                    } else {
                                        app.model_removal_offer = app.profile_source.as_deref().and_then(|original|
                                            crate::view_remove_model::Offer::open(request.id, admitted, quiet, original, &app.saved_prefs, now));
                                        accepted = app.model_removal_offer.is_some();
                                    }
                                    if accepted { app.model_removal_notice = None; }
                                    if let Some(until) = app.model_removal.deadline()
                                        .or_else(|| app.model_removal_offer.as_ref().map(|offer| offer.deadline())) {
                                        remote_deadline = Some(remote_deadline.map_or(until, |prior| prior.min(until)));
                                    }
                                }
                            }
                            Action::OfferApply if pending_settings.is_none() && request.expected_revision == scope.profile => {
                                if let Some(until) = app.offer_split_apply(scope, request.id) {
                                    remote_deadline = Some(remote_deadline.map_or(until, |previous| previous.min(until)));
                                    accepted = true;
                                }
                            }
                            Action::ConfirmApply(ticket) if pending_settings.is_none() && request.expected_revision == scope.profile => {
                                if let Some(guard) = view.tune_page_guard(proof, scope.page) {
                                    let current_topology = scope.topology;
                                    let guard = std::sync::Arc::new(move || guard()
                                        && unsafe { ps_view_topology_epoch() } == current_topology);
                                    if let Some(until) = app.confirm_split_apply(scope, ticket, guard, &state.owner_context) {
                                        remote_deadline = Some(remote_deadline.map_or(until, |previous| previous.min(until)));
                                        accepted = true;
                                    }
                                }
                            }
                            Action::StartHoldout if pending_settings.is_none() => {
                                if let Some(guard) = view.tune_page_guard(proof, scope.page) {
                                    if let Some(until) = app.start_split_holdout(scope, request.expected_revision, guard) {
                                        remote_deadline = Some(remote_deadline.map_or(until, |previous| previous.min(until)));
                                        accepted = true;
                                    }
                                }
                            }
                            Action::AdvanceHoldout(stage) if request.expected_revision == scope.profile => {
                                accepted = app.split_tune.holdout_job.as_ref().is_some_and(|job|
                                    job.advance(Some(scope), app.split_tune.verified.as_ref(), stage));
                            }
                            Action::CancelHoldout => {
                                app.cancel_split_tune();
                                accepted = true;
                            }
                            Action::Capture(_) | Action::Fit if pending_settings.is_none() => {
                                if view.tune_page_ticket(proof) == Some(scope.page) {
                                    accepted = app.capture_split_tune(intent.action, scope, request.expected_revision);
                                }
                            }
                            _ => {}
                        }
                    }
                    if !accepted || intent.action != Action::Connect { app.split_tune.reply(request, accepted); }
                } else if let crate::view_settings::Edit::TuneDraft(edit) = request.edit {
                    let result = tune_scope.zip(tune_owner).and_then(|((checked, scope), owner)| {
                        if Some(checked) != proof || !new_work || request.expected_revision != scope.settings_revision
                            || !view.theme_focus_still_valid(checked) { return None; }
                        let (_, current) = tune_draft.as_mut().filter(|(admitted, _)| *admitted == checked)?;
                        current.apply(scope, owner, edit)
                    });
                    if result.is_some() { tune_projection = result; }
                    tune_reply = Some((request.generation, tune_wire::Reply {
                        request: request.id, epoch: request.focus_epoch, accepted: result.is_some(),
                    }));
                } else if let crate::view_settings::Edit::SetupDraft(pick) = request.edit {
                    let result = setup_listing.as_mut().filter(|(admitted, _)| {
                        Some(*admitted) == proof && new_work && request.expected_revision == [0; 32]
                            && view.theme_focus_still_valid(*admitted)
                    }).and_then(|(_, listing)| listing.select((request.generation, request.focus_epoch),
                        setup_revision?, pick, &app.wizard, &app.ports));
                    if result.is_some() {
                        setup_projection = result;
                        setup_binding = None;
                        setup_witness = None;
                        app.setup_health.revoke();
                        if let Some(save) = &app.setup_save { save.revoke(); }
                        setup_check = if app.setup_health.busy() { CheckView::Retiring }
                            else if setup_available { CheckView::Available } else { CheckView::StandardOnly };
                    }
                    setup_reply = Some((request.generation, setup_wire::Reply {
                        request: request.id, epoch: request.focus_epoch, accepted: result.is_some(),
                    }));
                } else if matches!(request.edit, crate::view_settings::Edit::PrepareSleep(_) | crate::view_settings::Edit::ConfirmSleep(_)) {
                    use crate::view_settings::Edit;
                    let accepted = (|| -> Option<()> {
                        let (focus, pane, epoch) = sleep_pane?;
                        let stamp = sleep_scope?;
                        if !new_work || wake_prepare.is_some() || proof != Some(focus) || !stamp.admits_wire(request)
                            || request.expected_revision != app.view_profile_revision()
                            || native_epoch != Some(epoch) { return None; }
                        let native_guard = view.wake_page_guard(focus, pane)?;
                        let guard: crate::alerts::PreviewGuard = std::sync::Arc::new(move ||
                            native_guard() && unsafe { ps_view_topology_epoch() } == epoch && crate::owner::active());
                        if !guard() { return None; }
                        let accepted = match request.edit {
                            Edit::PrepareSleep(intent) if intent.pane == pane.0 =>
                                app.offer_sleep_policy(stamp, request.id),
                            Edit::ConfirmSleep(intent) if intent.pane == pane.0 =>
                                app.confirm_sleep_policy(stamp, intent.ticket, guard, &state.owner_context),
                            _ => false,
                        };
                        if !accepted { return None; }
                        if let Some(until) = app.sleep_writer.deadline().or_else(|| app.sleep_offer.as_ref().map(|o| o.deadline())) {
                            remote_deadline = Some(remote_deadline.map_or(until, |prior| prior.min(until)));
                        }
                        Some(())
                    })();
                    if accepted.is_none() && sleep_scope.is_some() && !app.sleep_writer.busy() && !app.sleep_writer.uncertain()
                        && proof.is_some_and(|p| sleep_pane.is_some_and(|(f, _, _)| f == p)) {
                        app.sleep_feedback = Some((app.view_profile_revision(), crate::view_wake_route::sleep_policy::Status::Rejected));
                    }
                } else if let crate::view_settings::Edit::CheckWakeRoute { pane } = request.edit {
                    if wake_available && wake_prepare.is_none() && request.expected_revision == [0; 32]
                        && setup_scope == Some((request.generation, request.focus_epoch)) {
                        if let Some(stamp) = wake_scope.as_ref().filter(|stamp| stamp.pane.0 == pane) {
                            if let (Some(source), Some(guard), Some(original)) = (app.setup_saved_source.clone(),
                                view.wake_page_guard(stamp.focus, stamp.pane), app.profile_source.clone()) {
                                if let Some(task) = crate::view_wake_route::Prepare::start(stamp.clone(),
                                    source, app.saved_prefs.clone(),
                                    app.paths.clone(), original, guard, state.owner_context.clone()) {
                                    remote_deadline = Some(remote_deadline.map_or(task.until, |prior| prior.min(task.until)));
                                    wake_result = None;
                                    wake_offer = None;
                                    wake_prepare = Some((stamp.clone(), task));
                                }
                            }
                        }
                    }
                } else if let crate::view_settings::Edit::ConfirmWakeContinuity { pane, ticket, personal_check } = request.edit {
                    if wake_available && !app.wake_writer.busy() && !app.wake_writer.uncertain()
                        && request.expected_revision == [0; 32]
                        && setup_scope == Some((request.generation, request.focus_epoch)) {
                        if let (Some(stamp), Some(offer)) = (wake_scope.as_ref().filter(|stamp| stamp.pane.0 == pane), wake_offer.take()) {
                            let result = (|| -> Option<()> {
                                let approved = offer.affirm(ticket, stamp, personal_check, Instant::now())?;
                                let source = app.setup_saved_source.clone()?;
                                let original = app.profile_source.clone()?;
                                let guard = view.wake_page_guard(stamp.focus, stamp.pane)?;
                                let task = crate::view_wake_route::WriteTask::start(approved, source,
                                    app.saved_prefs.clone(), app.paths.clone(), original, guard,
                                    state.owner_context.clone()).ok()?;
                                let until = task.until;
                                app.wake_writer.adopt(task).ok()?;
                                remote_deadline = Some(remote_deadline.map_or(until, |prior| prior.min(until)));
                                Some(())
                            })();
                            if result.is_none() { wake_result = Some((stamp.clone(), false)); }
                        }
                    }
                } else if let crate::view_settings::Edit::SetupCheck(intent) = request.edit {
                    let accepted = (|| -> Option<()> {
                        if !setup_available || !app.setup_serial_available() || request.expected_revision != [0; 32] {
                            return None;
                        }
                        let proof = setup_proof?;
                        let scope = setup_scope?;
                        let revision = setup_revision?;
                        if (request.generation, request.focus_epoch) != scope { return None; }
                        let guard = view.setup_health_guard(proof)?;
                        let selected = match intent {
                            setup_wire::CheckIntent::Prepare(selected) | setup_wire::CheckIntent::Confirm { selected, .. }
                            | setup_wire::CheckIntent::Use { selected, .. } => selected,
                        };
                        let (admitted, listing) = setup_listing.as_mut()?;
                        if *admitted != proof { return None; }
                        let port = listing.selected_for_check(scope, revision, selected, &app.wizard, &app.ports)?.to_owned();
                        let binding = (proof, exit_epoch, setup_profile, selected);
                        let owner = state.owner_context.clone();
                        match intent {
                            setup_wire::CheckIntent::Prepare(_) => {
                                if app.setup_save.is_some() || !setup_check.can_prepare() {
                                    return None;
                                }
                                let executable = app.executable.clone();
                                app.setup_health.prepare_review(executable, port, None, move || owner.request_repaint()).ok()?;
                                setup_binding = Some(binding);
                                setup_check = CheckView::Preparing;
                            }
                            setup_wire::CheckIntent::Confirm { offer, .. } => {
                                if setup_binding != Some(binding) || setup_check != CheckView::Confirm(offer) { return None; }
                                if app.setup_save.is_some() { return None; }
                                match app.setup_health.confirm_review(offer, guard, move || owner.request_repaint()) {
                                    Ok(()) => setup_check = CheckView::Checking,
                                    Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {
                                        setup_check = CheckView::ReviewExpired;
                                        return None;
                                    }
                                    Err(_) => return None,
                                }
                            }
                            setup_wire::CheckIntent::Use { witness, .. } => {
                                if setup_binding != Some(binding) || app.setup_save.is_some()
                                    || !matches!(setup_check, CheckView::ReadyC3(id) | CheckView::ReadyS3(id) if id == witness)
                                    || !setup_witness.as_ref().is_some_and(|(id, route, _)| *id == witness && route.current(Instant::now()))
                                { return None; }
                                let observed = match setup_check {
                                    CheckView::ReadyC3(_) => crate::firmware::Board::C3,
                                    CheckView::ReadyS3(_) => crate::firmware::Board::S3,
                                    _ => return None,
                                };
                                let (_, route, alpha13) = setup_witness.take()?;
                                let source = route.reopen_witness(observed, alpha13, Instant::now())?;
                                let task = super::setup_source_save::SaveTask::start(route, app.paths.clone(),
                                    app.saved_prefs.clone(), app.profile_source.clone(), guard, move || owner.request_repaint()).ok()?;
                                app.setup_pending_source = Some(source);
                                app.setup_save = Some(task);
                                setup_check = CheckView::Saving;
                            }
                        }
                        Some(())
                    })().is_some();
                    setup_reply = Some((request.generation, setup_wire::Reply {
                        request: request.id, epoch: request.focus_epoch, accepted,
                    }));
                } else if request.edit == crate::view_settings::Edit::DiscoverInputMonitors {
                    input_monitors = None;
                    input_catalog = None;
                    let job = proof.zip(native_epoch).filter(|(proof, _)| {
                        new_work && input_monitor_check.is_none() && scoped_input.is_none()
                            && input_assignment.is_none() && input_settlement.is_none() && pending_settings.is_none() && request.expected_revision == [0; 32]
                            && view.theme_focus_still_valid(*proof)
                    }).and_then(|(proof, epoch)| app.discover_input_monitors(request, proof, epoch, &state.owner_context));
                    if let Some(job) = job { input_monitor_check = Some(job); }
                    else {
                        crate::view_input::remember_reply(&mut scoped_input_reply, request.generation, crate::view_input::Reply {
                            request: request.id, epoch: request.focus_epoch, outcome: crate::view_input::Outcome::MonitorsNotFound,
                        });
                    }
                } else if let crate::view_settings::Edit::ScanDiscoveredMonitor(pick) = request.edit {
                    input_catalog = None;
                    let job = proof.zip(native_epoch).filter(|(proof, _)| {
                        new_work && input_monitor_check.is_none() && scoped_input.is_none()
                            && input_assignment.is_none() && input_settlement.is_none() && pending_settings.is_none() && request.expected_revision == [0; 32]
                            && app.scoped_input_assignment_ready() && view.theme_focus_still_valid(*proof)
                    }).and_then(|(proof, epoch)| {
                        let (catalog, admitted, observed) = input_monitors.as_ref()?;
                        if proof != *admitted || epoch != *observed { return None; }
                        let scoped = catalog.select(pick, app.input_epoch, &app.input_targets, Instant::now())?;
                        let guard = view.preview_guard(proof)?;
                        app.begin_scoped_input_job(request, scoped, true, proof, guard, epoch, Some(catalog.expires()), &state.owner_context)
                    });
                    if let Some(job) = job { scoped_input = Some(job); }
                    else {
                        crate::view_input::remember_reply(&mut scoped_input_reply, request.generation, crate::view_input::Reply {
                            request: request.id, epoch: request.focus_epoch, outcome: crate::view_input::Outcome::InputReadUnavailable,
                        });
                    }
                } else if let crate::view_settings::Edit::RemoveInput(pick) = request.edit {
                    let admitted = proof.zip(native_epoch).filter(|(proof, _)| {
                        new_work && scoped_input.is_none() && input_assignment.is_none() && input_settlement.is_none()
                            && pending_settings.is_none() && request.expected_revision == [0; 32]
                            && app.input_epoch == pick.epoch && app.scoped_input_assignment_ready()
                            && view.theme_focus_still_valid(*proof)
                    }).and_then(|(proof, epoch)| {
                        crate::view_input::PendingAssignment::remove(request, proof, epoch, exit_epoch,
                            app.paths.clone(), app.input_targets.clone(), pick, app.active_keys.clone(),
                            app.registered_keys.as_ref().map(crate::shortcuts::Shortcuts::registrar_handle),
                            state.owner_context.clone())
                    });
                    if let Some(job) = admitted {
                        input_catalog = None;
                        remote_deadline = job.arm_deadline(remote_deadline);
                        input_assignment = Some(job);
                    } else {
                        crate::view_input::remember_reply(&mut scoped_input_reply, request.generation, crate::view_input::Reply {
                            request: request.id, epoch: request.focus_epoch, outcome: crate::view_input::Outcome::InputNotSaved,
                        });
                    }
                } else if let crate::view_settings::Edit::AssignInput(pick) = request.edit {
                    let enrolled = proof.zip(native_epoch).filter(|(proof, _)| {
                        new_work && scoped_input.is_none() && input_assignment.is_none() && input_settlement.is_none() && pending_settings.is_none()
                            && request.expected_revision == [0; 32] && app.scoped_input_assignment_ready()
                            && view.theme_focus_still_valid(*proof)
                    }).and_then(|(proof, epoch)| {
                        let (catalog, checked, observed, slot) = input_catalog.as_ref()?;
                        if *checked != proof || *observed != epoch
                            || !catalog.available_for(app.input_epoch, &app.input_targets, Instant::now())
                        { return None; }
                        crate::view_input::PendingAssignment::start(request, proof, epoch, exit_epoch,
                            app.paths.clone(), catalog.clone(), *slot, pick, app.active_keys.clone(),
                            app.registered_keys.as_ref().map(crate::shortcuts::Shortcuts::registrar_handle), state.owner_context.clone())
                    });
                    if let Some(job) = enrolled {
                        remote_deadline = job.arm_deadline(remote_deadline);
                        input_assignment = Some(job);
                    } else {
                        crate::view_input::remember_reply(&mut scoped_input_reply, request.generation, crate::view_input::Reply {
                            request: request.id, epoch: request.focus_epoch, outcome: crate::view_input::Outcome::InputNotSaved,
                        });
                    }
                } else if let crate::view_settings::Edit::SwitchInput(pick) | crate::view_settings::Edit::ScanInput(pick) = request.edit {
                    let read_only = matches!(request.edit, crate::view_settings::Edit::ScanInput(_));
                    if read_only { input_catalog = None; }
                    let admitted = proof.zip(native_epoch).filter(|(proof, _)| {
                        new_work && scoped_input.is_none() && input_assignment.is_none() && input_settlement.is_none() && pending_settings.is_none()
                            && request.expected_revision == [0; 32]
                            && view.theme_focus_still_valid(*proof)
                    }).and_then(|(proof, epoch)| {
                        let guard = view.preview_guard(proof)?;
                        let scoped = crate::view_input::Scope::admit(pick, app.input_epoch, &app.input_targets)?;
                        app.begin_scoped_input_job(request, scoped, read_only, proof, guard, epoch, None, &state.owner_context)
                    });
                    if let Some(job) = admitted {
                        scoped_input = Some(job);
                    } else {
                        crate::view_input::remember_reply(&mut scoped_input_reply, request.generation, crate::view_input::Reply {
                            request: request.id, epoch: request.focus_epoch, outcome: if read_only { crate::view_input::Outcome::InputReadUnavailable }
                                else { crate::view_input::Outcome::NotLaunched },
                        });
                    }
                } else if let crate::view_settings::Edit::OledChooseOverrides(index) = request.edit {
                    oled_override_selection = proof.filter(|proof| screen_ready && pending_settings.is_none()
                        && request.expected_revision == screen_revision && view.theme_focus_still_valid(*proof))
                        .and_then(|proof| crate::view_oled_rules::OverrideSelection::select(&app.oled.settings, request.id, index, proof));
                    oled_override_reply = Some((request.generation, crate::view_oled_rules::CatalogStatus {
                        request: request.id, epoch: request.focus_epoch, success: oled_override_selection.is_some(), capture: false,
                    }));
                } else if let crate::view_settings::Edit::OledScreenOverride(change) = request.edit {
                    let admitted = proof.zip(native_epoch).filter(|(proof, epoch)| {
                        screen_ready && pending_settings.is_none() && request.expected_revision == screen_revision
                            && view.theme_focus_still_valid(*proof)
                            && oled_override_selection.as_ref().zip(screen_labels.as_ref()).is_some_and(|(selection, labels)|
                                selection.permits(&app.oled.settings, *proof, change, labels, *epoch, Instant::now()))
                    });
                    if let Some((proof, epoch)) = admitted {
                        match app.prepare_oled_rule_change(crate::view_oled_rules::RuleChange::Override(change),
                            request.expected_revision, &state.owner_context) {
                            Ok(job) => pending_settings = Some((request, proof, exit_epoch, epoch, job)),
                            Err(error) => view.settings_result(request, Err(error)),
                        }
                    } else { view.settings_replied(request, None); }
                } else if request.edit == crate::view_settings::Edit::OledScreensDiscover {
                    screen_catalog = None;
                    screen_labels = None;
                    let launch = proof.zip(native_epoch).filter(|(proof, _)| {
                        screen_ready && request.expected_revision == screen_revision && pending_settings.is_none()
                            && screen_discovery.is_none() && view.theme_focus_still_valid(*proof)
                    }).and_then(|(proof, epoch)| crate::view_oled_rules::ScreenDiscovery::launch(
                        state.owner_context.clone()).map(|job| (proof, epoch, job)));
                    if let Some((proof, epoch, job)) = launch {
                        screen_discovery = Some((request, proof, epoch, job));
                    } else {
                        screen_status = Some((request.generation, crate::view_oled_rules::CatalogStatus {
                            request: request.id, epoch: request.focus_epoch, success: false, capture: false,
                        }));
                    }
                } else if let crate::view_settings::Edit::OledScreenAdd(pick) = request.edit {
                    let admitted = proof.zip(native_epoch).filter(|(proof, _)| {
                        screen_ready && request.expected_revision == screen_revision && pending_settings.is_none()
                            && screen_discovery.is_none() && view.theme_focus_still_valid(*proof)
                    }).and_then(|(proof, epoch)| {
                        let (catalog, listed, listed_epoch, revision) = screen_catalog.as_ref()?;
                        if *listed != proof || *listed_epoch != epoch || *revision != request.expected_revision { return None; }
                        let id = catalog.resolve(pick, Instant::now())?.to_owned();
                        Some((proof, epoch, id))
                    });
                    if let Some((proof, epoch, id)) = admitted {
                        match app.prepare_oled_screen_change(crate::view_oled_rules::ScreenChange::Add(id),
                            request.expected_revision, &state.owner_context) {
                            Ok(job) => pending_settings = Some((request, proof, exit_epoch, epoch, job)),
                            Err(error) => view.settings_result(request, Err(error)),
                        }
                    } else { view.settings_replied(request, None); }
                } else if request.edit == crate::view_settings::Edit::CheckDisplayStatus {
                    let proof = proof.filter(|proof| new_work && pending_display.is_none()
                        && request.expected_revision == [0; 32] && view.theme_focus_still_valid(*proof));
                    if proof.is_some() { saver_offer = None; }
                    if let Some((proof, job)) = proof.and_then(|proof| app.check_view_display(&state.owner_context).map(|job| (proof, job))) {
                        pending_display = Some((request, proof, exit_epoch, app.view_profile_revision(), job));
                    } else {
                        super::settings_view::remember_display_read(&mut display_reply, request.generation, super::settings_view::DisplayReadReply {
                            request: request.id, epoch: request.focus_epoch, reading: None,
                        });
                    }
                } else if matches!(request.edit, crate::view_settings::Edit::DisplayGroup(_))
                    && (scoped_input.is_some() || input_assignment.is_some() || input_settlement.is_some())
                {
                    view.settings_result(request, Err("Wait for the monitor input change to finish.".into()));
                } else if let (Some(native_epoch), Some(proof)) = (native_epoch, proof.filter(|proof| new_work && !crate::view_camera::test_active() && pending_settings.is_none() && view.theme_focus_still_valid(*proof))) {
                    let needs_labels = matches!(request.edit,
                        crate::view_settings::Edit::OledSoftwareEnable | crate::view_settings::Edit::OledBrightnessEnable);
                    if needs_labels && !screen_labels.as_ref().is_some_and(|labels|
                        labels.authorize(&app.oled.settings, proof, native_epoch, Instant::now()))
                    {
                        view.settings_result(request, Err("Check the selected displays before enabling protection.".into()));
                    } else {
                        let prepared = match request.edit {
                            crate::view_settings::Edit::DisplayGroup(change) =>
                                app.prepare_display_group(change, request, native_epoch, &state.owner_context),
                            _ => app.prepare_scoped_settings(request.edit, request.expected_revision, &state.owner_context),
                        };
                        match prepared {
                            Ok(job) => pending_settings = Some((request, proof, exit_epoch, native_epoch, job)),
                            Err(error) => view.settings_result(request, Err(error)),
                        }
                    }
                } else { view.settings_replied(request, None); }
            }
            if let Some((request, proof, started_exit, started_topology, job)) = &mut pending_settings {
                let camera_until = match request.edit {
                    crate::view_settings::Edit::SelectCamera(select) => camera_listing.as_ref().and_then(|(listing, admitted, until)| {
                        (*admitted == *proof && listing.resolve((request.generation, request.focus_epoch),
                            request.expected_revision, select, app.camera_selection_ready()).is_some()).then_some(*until)
                    }),
                    _ => None,
                };
                let saver_until = match request.edit {
                    crate::view_settings::Edit::SaveSystemSaver(check) => saver_offer
                        .filter(|(id, admitted, revision, _)| *id == check && *admitted == *proof && *revision == request.expected_revision)
                        .map(|(_, _, _, until)| until),
                    _ => None,
                };
                let requires_saver_lease = matches!(request.edit, crate::view_settings::Edit::SaveSystemSaver(_));
                let app_until = match request.edit {
                    crate::view_settings::Edit::OledAdd(pick) => app_catalog.as_ref().and_then(|(catalog, original, revision, until)|
                        (*original == *proof && *revision == request.expected_revision && catalog.resolve(pick).is_some())
                            .then_some(*until)),
                    _ => None,
                };
                let requires_app_lease = matches!(request.edit, crate::view_settings::Edit::OledAdd(_));
                let screen_until = match request.edit {
                    crate::view_settings::Edit::OledScreenAdd(pick) => screen_catalog.as_ref().and_then(
                        |(catalog, listed, epoch, revision)| {
                            (*listed == *proof && *epoch == *started_topology && *revision == request.expected_revision
                                && catalog.resolve(pick, Instant::now()).is_some()).then(|| catalog.expires())
                        }),
                    _ => None,
                };
                let requires_screen_lease = matches!(request.edit, crate::view_settings::Edit::OledScreenAdd(_));
                let needs_enable_labels = matches!(request.edit,
                    crate::view_settings::Edit::OledSoftwareEnable | crate::view_settings::Edit::OledBrightnessEnable);
                let enable_labels_until = screen_labels.as_ref().filter(|labels|
                    labels.authorize(&app.oled.settings, *proof, *started_topology, Instant::now())).map(|labels| labels.until);
                let override_lease = if let crate::view_settings::Edit::OledScreenOverride(change) = request.edit {
                    oled_override_selection.as_ref().zip(screen_labels.as_ref()).and_then(|(selection, labels)|
                        selection.permits(&app.oled.settings, *proof, change, labels, *started_topology, Instant::now())
                            .then_some(labels.until))
                } else { None };
                let requires_override_lease = matches!(request.edit, crate::view_settings::Edit::OledScreenOverride(_));
                let requires_camera_lease = matches!(request.edit, crate::view_settings::Edit::SelectCamera(_));
                let group_route_ready = !matches!(request.edit, crate::view_settings::Edit::DisplayGroup(_))
                    || (scoped_input.is_none() && input_assignment.is_none() && input_settlement.is_none());
                if let Some(result) = app.poll_scoped_settings(job, &state.owner_context, ||
                    can_save && group_route_ready && exit_epoch == *started_exit && view.theme_focus_still_valid(*proof)
                        && (!requires_camera_lease || camera_until.is_some_and(|until| Instant::now() < until))
                        && (!requires_saver_lease || saver_until.is_some_and(|until| Instant::now() < until))
                        && (!requires_app_lease || app_until.is_some_and(|until| Instant::now() < until))
                        && (!requires_screen_lease || screen_until.is_some_and(|until| Instant::now() < until))
                        && (!needs_enable_labels || enable_labels_until.is_some_and(|until| Instant::now() < until))
                        && (!requires_override_lease || override_lease.is_some_and(|until| Instant::now() < until))
                        && topology.as_ref().map(TopologyWindow::epoch) == Some(*started_topology)
                ) {
                    if !job.cancellation_reported() {
                        view.settings_result(*request, result);
                    }
                    pending_settings = None;
                } else if job.take_cancelled_notice() {
                    view.settings_replied(*request, None);
                }
            }
            if let Some(request) = view.take_theme() {
                let proof = view.theme_focus_proof((request.generation, request.focus_epoch));
                if new_work {
                    if let Some(proof) = proof.filter(|proof| view.theme_focus_still_valid(*proof)) {
                        let origin = super::AppearanceOrigin::Remote {
                            generation: request.generation, focus_epoch: request.focus_epoch, request: request.id,
                        };
                        let result = app.begin_appearance(super::theme_from_view(request.theme), request.expected_revision,
                            origin, &state.owner_context);
                        match result {
                            Ok(None) => view.capture_theme(request, proof, exit_epoch),
                            Ok(Some(revision)) => view.theme_replied(request, Ok(revision)),
                            Err(error) => view.theme_replied(request, Err(error)),
                        }
                    } else { view.theme_replied(request, Err("Not foreground.".into())); }
                } else { view.theme_replied(request, Err("PresSense is closing.".into())); }
            }
            if let Some((super::AppearanceOrigin::Remote { request, .. }, result)) =
                app.poll_appearance(&state.owner_context, true, |origin| match origin {
                    super::AppearanceOrigin::Remote { request, .. } => can_save && view.current_theme_proof(request, exit_epoch),
                    _ => false,
                })
            {
                view.finish_theme_reply(request, result);
            }
            for until in [app.setup_health.deadline(), app.setup_save.as_ref().and_then(|save| save.deadline()),
                setup_witness.as_ref().map(|(_, route, _)| route.deadline())].into_iter().flatten()
            {
                remote_deadline = Some(remote_deadline.map_or(until, |current| current.min(until)));
            }
            let gate = if app.closing || app.tray_quit_blocked() {
                super::no_tray_close::Gate::SetupBusy
            } else if pending_settings.is_some() || view.close_waits_for_theme()
                || app.pending_appearance.is_some() || app.display_save.is_some() {
                super::no_tray_close::Gate::WaitingForSave
            } else if app.settings_changed() || !app.autosave.error.is_empty() || app.input_targets != app.input_draft {
                super::no_tray_close::Gate::SaveFailed
            } else {
                super::no_tray_close::Gate::Ready
            };
            let close_revision = topology.as_ref().map(|topology| app.quick_lifecycle(topology.epoch(), false).revision);
            if let Some(deadline) = view.poll_close(gate, Instant::now(), close_revision) {
                remote_deadline = Some(remote_deadline.map_or(deadline, |current| deadline.min(current)));
            }
            drop(app);
            let subscription = {
                let app = state.model.borrow();
                app.split_overview_scope.filter(|_| app.hidden && !app.closing)
            };
            let current_saver_offer = saver_offer.filter(|(_, proof, _, until)|
                    Instant::now() < *until && view.theme_focus_still_valid(*proof))
                .map(|(id, _, _, _)| id);
            let blip_scope = subscription.zip(view.foreground_ticket());
            if range_scope != blip_scope {
                range_scope = blip_scope;
                range_blip = Default::default();
            }
            let projected = view.foreground_projection(subscription, || {
                let app = state.model.borrow();
                let tick = super::range_blip::monotonic_ms();
                let now = Instant::now();
                let observation = app.status(now);
                let copy = app.overview_copy(true, &observation);
                let sample = (blip_scope.is_some() && !app.prefs.paused && !app.split_stopped_fixture && !app.input_demo).then(||
                    super::range_blip::Sample::from_observation(observation, now)).flatten();
                let range = range_blip.update(sample, now).zip(sample).and_then(|(depth, sample)|
                    super::range_blip::Projection::from_report(depth, tick, sample.until.saturating_duration_since(now)));
                use crate::view_process::bounded_label;
                crate::view_process::Snapshot {
                    updates: Some(app.update_information.projection()),
                    range_depth: range,
                    overview_debug: app.debug_overview_projection(blip_scope.is_some()),
                    quick_hints: (!app.split_stopped_fixture && !app.input_demo).then(|| {
                        let mut hints = super::quick_access::Hints::from_owner(&app);
                        hints.lifecycle = topology.as_ref().map(|topology| app.quick_lifecycle(topology.epoch(), quick_quiet));
                        hints.reply = quick_reply.filter(|(generation, reply)| subscription == Some((*generation, reply.epoch)))
                            .map(|(_, reply)| reply);
                        hints
                    }),
                    title: bounded_label(copy.title, 64),
                    reason: bounded_label(&copy.reason, 224),
                    next: bounded_label(copy.next, 128),
                    theme: Some(app.committed_view_theme()), reply: None, theme_writable: false,
                    settings: Some({
                        let mut general = app.general_view_state();
                        general.wake_prepare = if app.wake_writer.uncertain() {
                            PrepareStatus::Unconfirmed
                        } else if app.wake_writer.busy() {
                            PrepareStatus::Saving
                        } else if !wake_available {
                            PrepareStatus::Unavailable
                        } else if let Some(ticket) = wake_scope.as_ref().and_then(|stamp|
                            wake_offer.as_ref()?.ticket(stamp, Instant::now())) {
                            PrepareStatus::Confirm(ticket)
                        } else {
                            match (wake_scope.as_ref(), wake_result.as_ref(), wake_prepare.as_ref()) {
                                (None, _, _) => PrepareStatus::Unavailable,
                                (Some(scope), Some((stamp, false)), _) if scope == stamp => PrepareStatus::NotVerified,
                                (Some(_), _, Some(_)) => PrepareStatus::Checking,
                                _ => PrepareStatus::Ready,
                            }
                        };
                        use crate::view_wake_route::sleep_policy::Status as Sleep;
                        let feedback = app.sleep_feedback.filter(|(rev, _)| *rev == app.view_profile_revision()).map(|(_, status)| status);
                        general.sleep_policy = if app.sleep_writer.uncertain() { Sleep::Unconfirmed }
                            else if app.sleep_writer.busy() { Sleep::Saving }
                            else if let Some(stamp) = sleep_scope {
                                app.sleep_offer.as_ref().and_then(|offer| offer.ticket(stamp, Instant::now()))
                                    .map_or(feedback.unwrap_or(Sleep::Available), Sleep::Confirm)
                            } else if feedback == Some(Sleep::Saved) { Sleep::Saved }
                            else { Sleep::Unavailable };
                        general
                    }),
                    hardware: Some(app.hardware_view_state()),
                    display: Some(app.display_view_summary(&state.owner_context)),
                    shade: (app.profile.value("away_action") == "software_shade").then_some(super::settings_view::ShadePreview {
                        blank: app.profile.value("shade_blank") == "true",
                        opacity: app.profile.number("opacity").min(95) as u8,
                    }),
                    shortcuts: Some(crate::app::shortcut_settings_view::ViewState::with_hdr(&app.saved_prefs.shortcuts, app.scoped_shortcut_mask(), app.hdr_shortcut_visible())),
                    shortcuts_editable: can_save && topology.is_some() && pending_settings.is_none()
                        && app.scoped_settings_ready() && !app.split_stopped_fixture,

                    effect_draft: (new_work && topology.is_some() && app.effect_edit_ready())
                        .then(|| super::effects_view::Draft::from_profile(&app.profile)).flatten(),
                    effect: (app.profile_source.as_deref().unwrap_or(super::DEFAULT_PROFILE) == app.profile.0)
                        .then(|| (crate::effects::OPTIONS.iter().position(|(key, _)| *key ==
                            app.profile.value("animation")).map_or(u8::MAX, |index| index as u8),
                            new_work && pending_effect.is_none() && !app.input_demo && !app.split_stopped_fixture)),
                    tune: Some(tune_summary.unwrap_or_else(|| app.scoped_tune_summary())),
                    tune_connection: Some(app.split_tune_projection(subscription, tune_pane_scope.map(|scope| scope.page))),
                    tune_draft: tune_projection,
                    tune_draft_revision: tune_scope.map(|(_, scope)| scope.settings_revision),
                    tune_reply: tune_reply.filter(|(generation, result)|
                        subscription == Some((*generation, result.epoch))).map(|(_, result)| result),
                    camera_selection_ready: new_work && !crate::view_camera::test_active() && pending_camera.is_none() && pending_settings.is_none()
                        && app.camera_selection_ready(),
                    camera_listing: camera_listing.as_ref().and_then(|(listing, _, _)| subscription.and_then(|scope| listing.project(scope))),
                    camera_test_reply: camera_test_reply.filter(|(generation, reply)| {
                        subscription == Some((*generation, reply.epoch))
                            && app.view_profile_revision() == reply.revision
                            && camera_listing.as_ref().is_some_and(|(listing, _, until)|
                                Instant::now() < *until && listing.id() == reply.listing)
                    })
                        .map(|(_, reply)| reply),
                    camera_status: camera_status.filter(|(generation, status)| subscription == Some((*generation, status.epoch)))
                        .map(|(_, status)| status),
                    display_groups: Some(crate::view_settings::Projection {
                        revision: app.scoped_revision(crate::view_settings::Revision::Preferences),
                        writable: new_work && topology.is_some() && pending_settings.is_none() && app.display_group_ready()
                            && scoped_input.is_none() && input_assignment.is_none() && input_settlement.is_none(),
                        reply: None,
                    }),
                    display_group_configured: !app.saved_prefs.groups.is_empty(),
                    display_group_clear_allowed: app.can_clear_display_group(),
                    display_check_available: can_save && !app.input_demo && !app.split_stopped_fixture
                        && !super::native::simulation_active() && pending_display.is_none(),
                    saver_offer: current_saver_offer,
                    display_read: display_reply.filter(|(generation, ack)| subscription == Some((*generation, ack.epoch)))
                        .map(|(_, ack)| ack),
                    setup: setup_projection.map(|projection| projection.with_check(setup_check)),
                    setup_draft_ready: setup_projection.is_some() && setup_proof.is_some() && new_work,
                    setup_reply: setup_reply.filter(|(generation, result)|
                        subscription == Some((*generation, result.epoch))).map(|(_, result)| result),
                    monitor_inputs: Some({
                        let mut inputs = crate::view_input::Projection::from_owner(app.input_epoch, &app.input_targets,
                            new_work && scoped_input.is_none() && input_assignment.is_none()
                                && input_settlement.is_none() && pending_settings.is_none() && topology.is_some() && app.scoped_input_switch_ready());
                        inputs.recovery = app.input_recovery.warning();
                        inputs.read_ready = inputs.ready && app.passive_input_read_ready();
                        inputs.add_ready = inputs.read_ready && input_monitor_check.is_none()
                            && app.scoped_input_assignment_ready() && crate::view_input::first_unused(&app.input_targets).is_some();
                        inputs.monitors = input_monitors.as_ref().map(|(catalog, _, _)| catalog.project());
                        inputs.catalog = input_catalog.as_ref().and_then(|(catalog, _, _, slot)|
                            catalog.project(*slot, app.input_epoch, &app.input_targets, Instant::now())).map(|mut checked| {
                                checked.assignable = inputs.ready && app.scoped_input_assignment_ready();
                                checked
                            });
                        inputs
                    }),
                    input_reply: scoped_input_reply.filter(|(generation, result)|
                        subscription == Some((*generation, result.epoch))).map(|(_, result)| result),
                    oled_capture_pending: app_capture.is_some(),
                    oled_apps: app_catalog.as_ref().map(|(catalog, _, _, _)| catalog.project()),
                    oled_app_status: app_catalog_status.filter(|(generation, reply)| subscription == Some((*generation, reply.epoch)))
                        .map(|(_, reply)| reply),
                    oled_rules: crate::view_oled_rules::Projection::from_off(&app.oled.settings,
                        screen_labels.as_ref().map(|labels| labels.readings.as_slice())).map(|mut rules| {
                        rules.labeled_listing = screen_labels.as_ref().map_or(0, |labels| labels.listing);
                        rules.override_panel = oled_override_selection.as_ref().and_then(|selected|
                            setup_proof.and_then(|proof| selected.project(&app.oled.settings, proof)));
                        rules.override_check = oled_override_reply.filter(|(generation, result)|
                            subscription == Some((*generation, result.epoch))).map(|(_, result)| result);
                        rules.screen_choices = screen_catalog.as_ref()
                            .and_then(|(catalog, _, _, _)| catalog.choices(Instant::now())).cloned();
                        rules.screen_check = screen_status.filter(|(generation, result)|
                            subscription == Some((*generation, result.epoch))).map(|(_, result)| result);
                        rules
                    }),
                    oled_can_enable_protection: can_save && topology.is_some() && pending_settings.is_none()
                        && app.scoped_oled_enable_ready()
                        && screen_labels.as_ref().is_some_and(|labels|
                            screen_topology == Some(labels.topology) && Instant::now() < labels.until
                                && crate::view_oled_rules::all_enabled_screens_visible(&app.oled.settings, &labels.readings)),
                    oled_scope: Some(crate::view_settings::Projection {
                        revision: app.scoped_revision(crate::view_settings::Revision::Protection),
                        writable: can_save && topology.is_some() && pending_settings.is_none()
                            && ((app.scoped_settings_ready() && app.oled.scoped_off_available()) || app.scoped_oled_rules_ready()),
                        reply: None,
                    }),
                    background: Some(app.background_state()),
                    startup: startup.project(startup_scope.is_some()),
                    #[cfg(feature = "developer-webhooks-transport")]
                    developer_events: developer.projection(&app.developer_events),
                    tray_close_editable: new_work && app.tray.is_some() && !app.split_stopped_fixture,
                    toast: app.preview_worker().and_then(|worker| worker.scoped_toasts(&state.owner_context)),
                    notifications: Some(super::settings_view::NotificationView {
                        rules: app.saved_prefs.notifications, context: app.alert_rule_context(),
                        preview_ready: can_save && pending_settings.is_none() && app.scoped_settings_ready()
                            && app.live.as_ref().is_some_and(|live| live.alerts.is_some()),
                        preview_running: scoped_preview.is_some(), preview_reply: None,
                        scope: crate::view_settings::Projection { revision: app.scoped_revision(crate::view_settings::Revision::Preferences),
                            writable: can_save && topology.is_some() && pending_settings.is_none() && app.scoped_settings_ready() && !super::native::alerts_retiring(), reply: None },
                    }),
                    absence: Some(crate::view_settings::Projection { revision: app.view_profile_revision(),
                        writable: can_save && topology.is_some() && pending_settings.is_none() && app.scoped_settings_ready(), reply: None }) }
            });
            if !projected {
                range_scope = None;
                range_blip = Default::default();
            }
        }
        #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
        if remote_view.is_none() {
            range_scope = None;
            range_blip = Default::default();
            scoped_preview.take();
            pending_display.take();
            pending_effect.take();
            setup_listing.take();
            setup_reply.take();
            tune_draft.take();
            tune_seed.take();
            tune_reply.take();
            scoped_input.take();
            scoped_input_reply.take();
            input_monitor_check.take();
            input_monitors.take();
            if let Some(staged) = &mut input_assignment {
                staged.stop.store(true, std::sync::atomic::Ordering::Release);
                use std::sync::mpsc::TryRecvError;
                let reservation = match staged.staged.try_recv() {
                    Ok(Ok(result)) => Some(result.reservation),
                    Ok(Err(reason)) => {
                        state.model.borrow_mut().observe_input_assignment(staged.request, reason, true);
                        Some(None)
                    }
                    Err(TryRecvError::Disconnected) => {
                        if staged.possibly_reserved.load(std::sync::atomic::Ordering::Acquire) {
                            state.model.borrow_mut().observe_input_assignment(staged.request, crate::view_input::Outcome::InputNotSavedKeysUnavailable, true);
                        }
                        Some(None)
                    }
                    Err(TryRecvError::Empty) => None,
                };
                if let Some(reservation) = reservation {
                    if let Some(receipt) = reservation.and_then(|r| r.cancel(Instant::now())) {
                        let until = receipt.until();
                        remote_deadline = Some(remote_deadline.map_or(until, |current| current.min(until)));
                        input_settlement = Some((staged.request, crate::view_input::Outcome::InputNotSaved, receipt));
                    }
                    input_assignment.take();
                }
            }
            input_catalog.take();
            screen_discovery.take();
            screen_labels.take();
            oled_override_selection.take();
            oled_override_reply.take();
            screen_catalog.take();
            screen_status.take();
            pending_apps.take();
            app_catalog.take();
            app_catalog_status.take();
            app_capture.take();
            pending_camera.take();
            camera_listing.take();
            camera_test.take();
            camera_test_reply.take();
            camera_status.take();
            display_reply.take();
            saver_offer.take();
            if let Some((_, _, _, _, job)) = &mut pending_settings {
                if state.model.borrow_mut().poll_scoped_settings(job, &state.owner_context, || false).is_some() {
                    pending_settings = None;
                }
            }
            let _ = state.model.borrow_mut().poll_appearance(&state.owner_context, true, |_| false);
        }
        if state.model.borrow().resident_exit_ready { return Ok(()); }
        if !state.model.borrow().hidden && !startup_blocks_standard { continue; }
        let child = None;
        #[cfg(all(any(debug_assertions, pressense_transient), not(test)))]
        let child = remote_view.as_ref().filter(|_| !waiting_reap_release)
            .map(crate::view_process::ViewProcess::process_handle).or(child);
        state.wait_dormant(remote_deadline.map(|deadline: Instant| deadline.saturating_duration_since(Instant::now())), child)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_schedule_keeps_the_earliest_deadline_and_rearms() {
        let schedule = Schedule::default();
        let now = Instant::now();
        let early = now + Duration::from_millis(5);
        let late = now + Duration::from_millis(10);
        assert!(schedule.note(late));
        assert!(schedule.note(early));
        assert!(!schedule.note(late));
        schedule.consume_due(now);
        assert_eq!(schedule.next(), Some(early));
        schedule.consume_due(early);
        assert_eq!(schedule.next(), None);
        assert!(schedule.note(late));
    }

    #[test]
    fn dormant_owner_can_receive_native_quit_without_creating_a_view() {
        use crate::native::Paths;
        use std::sync::mpsc;

        let (started, service) = mpsc::channel();
        let (finished, result) = mpsc::channel();
        let owner = std::thread::spawn(move || {
            let temp = tempfile::tempdir().unwrap();
            let result = run("PresSense dormant owner fixture", eframe::NativeOptions::default(), |ctx| {
                let paths = Paths::new(temp.path().join("unused-helper"), temp.path().into(), true);
                let mut app = Desktop::new_inner(ctx, paths, std::path::PathBuf::new(), true, false, true);
                app.hidden = true;
                started.send((unsafe { GetCurrentThreadId() }, ctx.clone(), app.window_route.clone(), app.action_tx.clone())).unwrap();
                Ok(app)
            });
            finished.send(result).unwrap();
        });

        let (thread_id, ctx, route, actions) = service.recv_timeout(Duration::from_secs(2)).unwrap();
        // Give the owner a chance to become idle, then send the same action as
        // the tray handler, without creating a native tray or settings window.
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(route.probe_window(), (false, false, false));
        route.dispatch(&ctx, &actions, platform::Action::Quit);
        let completed = result.recv_timeout(Duration::from_secs(2));
        if completed.is_err() {
            unsafe { PostThreadMessageW(thread_id, WM_QUIT, 0, 0); }
            let _ = result.recv_timeout(Duration::from_secs(2));
        }
        if owner.is_finished() { owner.join().unwrap(); }
        assert_eq!(completed, Ok(Ok(())));
        assert_eq!(route.probe_window(), (false, false, false));
    }

    #[test]
    #[ignore = "requires the sealed no-device pressense_desktop_pipe_fixture executable"]
    fn background_start_receives_gated_readiness_without_a_view() {
        for scenario in [StartupCase::Running, StartupCase::Paused, StartupCase::Changed, StartupCase::Cancelled] {
            check_background_start(scenario);
        }
    }

    #[derive(Clone, Copy, Debug)]
    enum StartupCase { Running, Paused, Changed, Cancelled }

    fn check_background_start(scenario: StartupCase) {
        use sha2::{Digest, Sha256};
        use std::sync::mpsc;
        let helper = std::path::PathBuf::from(std::env::var_os("PRESSENSE_SAFE_PIPE_FIXTURE").unwrap());
        assert_eq!(helper.file_name().unwrap(), "pressense_desktop_pipe_fixture.exe");
        assert_eq!(hex::encode(Sha256::digest(std::fs::read(&helper).unwrap())),
            std::env::var("PRESSENSE_SAFE_PIPE_FIXTURE_SHA256").unwrap());
        let temp = tempfile::tempdir().unwrap();
        let paths = crate::native::Paths::new(helper, temp.path().into(), true);
        let saved = crate::native::Preferences {
            port: "COM0".into(),
            tray: true,
            start_at_login: true,
            paused: matches!(scenario, StartupCase::Paused),
            ..Default::default()
        };
        std::fs::write(&paths.prefs, serde_json::to_vec(&saved).unwrap()).unwrap();
        std::fs::write(&paths.profile, crate::native::DEFAULT_PROFILE).unwrap();
        let owner = egui::Context::default();
        let mut message = MSG::default();
        let thread_id = unsafe {
            PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
            GetCurrentThreadId()
        };
        let schedule = install_waker(&owner, thread_id);
        let (release, gate) = mpsc::channel::<()>();
        let mut app = Desktop::new_inner(&owner, paths, std::path::PathBuf::new(), false, false, true);
        assert!(app.prefs.start_at_login);
        app.hidden = true;
        // Like autostart, request checked startup before the resident model is
        // installed and before any frame. Block the result until the idle pass.
        let completed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        app.begin_checked_start_using(&owner, {
            let completed = completed.clone();
            move |agent, profile, prefs, repaint| {
                crate::app::prepared::Running::spawn(repaint, move |_, cancelled| {
                    use std::sync::atomic::Ordering;
                    gate.recv().map_err(|_| crate::control::Fault::Denied)?;
                    completed.store(true, Ordering::Release);
                    if cancelled.load(Ordering::Acquire) { return Err(crate::control::Fault::Denied); }
                    Ok(crate::app::prepared::Prepared::pipe_fixture(&agent, profile, prefs))
                })
            }
        });
        app.resident_context = Some(owner.clone());
        let resident = Resident {
            model: RefCell::new(app),
            owner_context: owner,
            window_context: RefCell::new(None),
            schedule,
            closing_view: Cell::new(false),
            topology_dirty: Cell::new(false),
            theme: Cell::new(egui::Theme::Light),
        };
        for _ in 0..2 { resident.update_dormant(); }
        assert!(resident.handle_messages());
        assert!(resident.model.borrow().display_start.is_some() && resident.model.borrow().live.is_none());
        match scenario {
            StartupCase::Changed => resident.model.borrow_mut().profile.set("absence_ms", 12345),
            StartupCase::Cancelled => { resident.model.borrow_mut().display_start = None; }
            _ => {}
        }
        // No unrelated window, input, or polling: let the fixture finish
        // while the real Windows owner waits on its message queue.
        let gate_releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            release.send(()).unwrap();
        });
        let expiry = Instant::now() + Duration::from_secs(2);
        loop {
            assert!(Instant::now() < expiry, "background startup or telemetry failed to wake its owner");
            resident.wait_dormant(Some(expiry.saturating_duration_since(Instant::now())), None).unwrap();
            assert!(resident.handle_messages());
            assert!(Instant::now() < expiry, "only the test timeout woke the owner");
            resident.update_dormant();
            let app = resident.model.borrow();
            assert!(app.hidden && !app.pending_tray_reopen && resident.window_context.borrow().is_none());
            if !completed.load(std::sync::atomic::Ordering::Acquire) { continue; }
            match scenario {
                StartupCase::Running | StartupCase::Paused => {
                    assert!(app.live.is_some(), "{scenario:?} startup failed: {}", app.notice);
                    let expected = if matches!(scenario, StartupCase::Paused) {
                        platform::MonitoringMenu::Paused
                    } else {
                        platform::MonitoringMenu::Running
                    };
                    assert_eq!(app.monitoring_menu(), expected);
                }
                StartupCase::Changed => {
                    assert!(app.display_start.is_none() && app.live.is_none());
                    assert!(app.notice.starts_with("Start canceled because"));
                }
                StartupCase::Cancelled => assert!(app.display_start.is_none() && app.live.is_none()),
            }
            break;
        }
        gate_releaser.join().unwrap();
        let mut app = resident.model.borrow_mut();
        app.restore();
        assert!(app.live.is_none());
        let deadline = Instant::now() + Duration::from_secs(2);
        while crate::native::retiring() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(!crate::native::retiring(), "fixture helper did not exit");
    }

    #[test]
    fn retired_monitor_wakes_dormant_owner_and_queues_restart() {
        use std::sync::mpsc;
        const CHILD: &str = "PRESSENSE_TEST_RESIDENT_DRAIN";
        // Isolate native retirement accounting and the bounded worker queue
        // from other parallel tests using the same facilities.
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "app::resident::tests::retired_monitor_wakes_dormant_owner_and_queues_restart"])
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let paths = crate::native::Paths::new(temp.path().join("missing-fixture"), temp.path().into(), true);
        let owner = egui::Context::default();
        let (send_wake, woke) = mpsc::channel();
        owner.set_request_repaint_callback(move |_| { let _ = send_wake.send(()); });
        let view = egui::Context::default();
        let mut app = Desktop::new_inner(&owner, paths, std::path::PathBuf::new(), false, false, true);
        app.hidden = true;
        app.resident_context = Some(owner.clone());
        app.prefs.port = "COM0".into();
        app.saved_prefs.port.clone_from(&app.prefs.port);
        let (finish, gate) = mpsc::channel::<()>();
        app.queue_monitor_drain(Some(&view), app.radar_port().into(), move || {
            let _ = gate.recv();
        });
        drop(view);
        for _ in 0..2 { let _ = owner.run(owner_input(None), |ctx| app.update_window(ctx, None)); }
        while woke.try_recv().is_ok() {}
        assert!(app.display_start.is_none() && app.monitor_drain.is_some());
        drop(finish);
        woke.recv_timeout(Duration::from_secs(2)).expect("retirement failed to wake the owner");
        let _ = owner.run(owner_input(None), |ctx| app.update_window(ctx, None));
        // The fixture helper is deliberately absent; only check that the
        // real restart path queued its normal prepared-start operation.
        assert!(app.hidden && app.display_start.is_some());
    }

    #[test]
    fn failed_renderer_queues_real_quit_and_waits_for_pending_display_work() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let paths = crate::native::Paths::new(temp.path().join("unused-helper"), temp.path().into(), true);
        let mut app = Desktop::new_inner(&ctx, paths, std::path::PathBuf::new(), true, false, true);
        assert!(app.tray.is_none());
        app.hidden = true;
        let (_held, pending) = std::sync::mpsc::channel();
        app.input_task = Some(pending);
        queue_failed_renderer_quit(&app);
        let _ = ctx.run(owner_input(None), |ctx| app.drain_tray(ctx, false));
        assert!(app.closing, "the actual action queue must reach canonical Quit");
        let now = Instant::now();
        app.advance_dormant_quit(&ctx, now);
        assert!(!app.resident_exit_ready && app.input_task.is_some());
        app.advance_dormant_quit(&ctx, now + Duration::from_secs(3));
        assert!(!app.resident_exit_ready && app.input_task.is_some());
        assert!(!app.closing && app.notice.contains("Quit canceled"));
    }

    #[test]
    fn stalled_dormant_display_quit_reopens_without_dropping_pending_work() {
        use std::sync::mpsc;
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let paths = crate::native::Paths::new(temp.path().join("unused-helper"), temp.path().into(), true);
        let mut app = Desktop::new_inner(&ctx, paths, std::path::PathBuf::new(), true, false, true);
        app.hidden = true;
        app.closing = true;
        let (_still_running, result) = mpsc::channel();
        app.input_task = Some(result);
        let since = Instant::now();
        app.advance_dormant_quit(&ctx, since);
        assert!(app.closing && app.hidden && !app.resident_exit_ready);
        app.advance_dormant_quit(&ctx, since + Duration::from_secs(3));
        assert!(!app.closing && app.input_task.is_some() && !app.resident_exit_ready);
        assert!(app.pending_tray_reopen && app.notice.contains("Quit canceled"));

        // A visible quit shares the same deadline, but stays visible rather
        // than requesting a new settings window when the guard cancels it.
        app.hidden = false;
        app.closing = true;
        app.pending_tray_reopen = false;
        assert!(!app.display_ready_to_quit(&ctx, since));
        assert!(!app.display_ready_to_quit(&ctx, since + Duration::from_secs(3)));
        assert!(!app.hidden && !app.closing && !app.pending_tray_reopen);
        assert!(app.input_task.is_some() && app.notice.contains("Quit canceled"));
    }

    #[test]
    fn configured_but_unavailable_tray_uses_bounded_visible_quit() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let paths = crate::native::Paths::new(temp.path().join("unused-helper"), temp.path().into(), true);
        let mut app = Desktop::new_inner(&ctx, paths, std::path::PathBuf::new(), true, false, true);
        app.prefs.tray = true;
        assert!(app.tray.is_none());
        app.latch_quit_if_no_tray();
        assert!(app.closing);
        let (_pending, result) = std::sync::mpsc::channel();
        app.input_task = Some(result);
        let start = Instant::now();
        assert!(!app.display_ready_to_quit(&ctx, start));
        assert!(!app.display_ready_to_quit(&ctx, start + Duration::from_secs(3)));
        assert!(!app.closing && !app.hidden && !app.pending_tray_reopen);
        assert!(app.input_task.is_some() && app.notice.contains("Quit canceled"));
    }

    #[test]
    fn owner_can_wake_the_view_for_successive_worker_results() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let owner = egui::Context::default();
        let wakes = Arc::new(AtomicUsize::new(0));
        owner.set_request_repaint_callback({
            let wakes = wakes.clone();
            move |_| { wakes.fetch_add(1, Ordering::Relaxed); }
        });
        for _ in 0..2 { let _ = owner.run(owner_input(None), |_| {}); }
        owner.request_repaint();
        for _ in 0..2 { let _ = owner.run(owner_input(None), |_| {}); }
        let before = wakes.load(Ordering::Relaxed);
        owner.request_repaint();
        assert_eq!(wakes.load(Ordering::Relaxed), before + 1);
    }

    #[test]
    fn positive_submillisecond_wait_does_not_spin() {
        let now = Instant::now();
        assert_eq!(timeout_ms(now + Duration::from_micros(1), now), 1);
        assert_eq!(timeout_ms(now, now), 0);
    }
}
