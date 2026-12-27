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
        if self.topology_dirty.replace(false) { app.invalidate_display_view(); }
        let _ = self.owner_context.run(owner_input(Some(self.theme.get())), |ctx| app.update_window(ctx, None));
    }

    fn wait_dormant(&self, timeout_cap: Option<Duration>) -> Result<(), String> {
        let timeout = self.schedule.next().map_or(u32::MAX, |due| timeout_ms(due, Instant::now()));
        let timeout = timeout_cap.map_or(timeout, |cap| timeout.min(
            cap.as_nanos().div_ceil(1_000_000).min(u128::from(u32::MAX - 1)) as u32
        ));
        let result = unsafe {
            MsgWaitForMultipleObjectsEx(0, std::ptr::null(), timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        };
        if result == WAIT_FAILED { return Err(std::io::Error::last_os_error().to_string()); }
        debug_assert!(result == 0 || result == WAIT_TIMEOUT);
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

struct View(Rc<Resident>);

impl eframe::App for View {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.0.schedule.consume_due(Instant::now());
        // Egui coalesces worker requests until the next pass on that specific
        // context. Rearm the owner's wake channel while the view drives steps.
        // No widgets or renderer run in this pass.
        let _ = self.0.owner_context.run(owner_input(None), |_| {});
        // Win32 may deliver messages during a native display/tray call. Keep
        // those hooks shallow; only the frame or the dormant pump owns Desktop.
        let mut app = self.0.model.borrow_mut();
        if self.0.topology_dirty.replace(false) { app.invalidate_display_view(); }
        app.update_window(ctx, Some(frame));
        if app.hidden { self.0.closing_view.set(true); }
        if let Some(due) = self.0.schedule.next() {
            ctx.request_repaint_after(due.saturating_duration_since(Instant::now()));
        }
    }
}

pub(crate) fn run(
    title: &str,
    mut options: eframe::NativeOptions,
    make: impl FnOnce(&egui::Context) -> StartupResult,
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

    loop {
        if !state.model.borrow().hidden {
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
            #[cfg(debug_assertions)]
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
        state.update_dormant();
        if state.model.borrow().resident_exit_ready { return Ok(()); }
        if !state.model.borrow().hidden { continue; }
        state.wait_dormant(None)?;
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
            resident.wait_dormant(Some(expiry.saturating_duration_since(Instant::now()))).unwrap();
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
