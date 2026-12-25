#![cfg_attr(windows, windows_subsystem = "windows")]

mod bridge;
mod model;
#[allow(dead_code)]
#[path = "../../src/telemetry.rs"]
mod telemetry;

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use gpui::{
    App, Bounds, Context, SharedString, Task, Window, WindowBounds, WindowOptions, div, prelude::*,
    px, rgb, size,
};
use model::{Draft, Guide, Step};
use telemetry::{Frame, Link, Presence};

const BACK: u32 = 0x101720;
const PANEL: u32 = 0x1a2633;
const TEXT: u32 = 0xe9f0f8;
const MUTED: u32 = 0xa9bbce;
const MINT: u32 = 0x87e8c2;
const AMBER: u32 = 0xf9c080;
const HELP: &str = "pressense-tune [--portable DIR] [--native FILE] [--self-test]\npressense-tune --help | --version";

struct Options {
    native: PathBuf,
    root: Option<PathBuf>,
    smoke: bool,
}

fn options() -> Result<Option<Options>, String> {
    let mut args = std::env::args_os().skip(1).peekable();
    if args
        .peek()
        .is_some_and(|arg| arg == "--help" || arg == "--version")
    {
        let first = args.next().unwrap();
        if args.next().is_some() {
            return Err("Use --help or --version alone.".into());
        }
        if first == "--help" {
            println!("{HELP}");
        } else {
            println!("PresSense Tuning {}", env!("CARGO_PKG_VERSION"));
        }
        return Ok(None);
    }
    let mut opts = Options {
        native: std::env::current_exe()
            .map_err(|error| error.to_string())?
            .with_file_name(format!("pressense{}", std::env::consts::EXE_SUFFIX)),
        root: None,
        smoke: false,
    };
    let mut native_supplied = false;
    while let Some(arg) = args.next() {
        let mut path = || {
            args.next()
                .filter(|p| !p.is_empty() && !p.to_string_lossy().starts_with("--"))
                .map(PathBuf::from)
                .ok_or_else(|| "Expected a path. Use --help.".to_owned())
        };
        match arg.to_str() {
            Some("--portable") if opts.root.is_none() => opts.root = Some(path()?),
            Some("--native") if !native_supplied => {
                opts.native = path()?;
                native_supplied = true;
            }
            Some("--self-test") if !opts.smoke => opts.smoke = true,
            _ => return Err("Unknown or repeated option. Use --help.".into()),
        }
    }
    Ok(Some(opts))
}

#[derive(Clone, Copy)]
enum Action {
    Start,
    Stop,
    Record,
    Restart,
    Reset,
    Cancel,
    Apply,
    Absence(i64),
    Return(i64),
    Hysteresis(i64),
    Gate(usize),
    Threshold { still: bool, delta: i32 },
    ReducedMotion,
}

struct Studio {
    native: PathBuf,
    port: Option<String>,
    profile: bridge::Profile,
    draft: Draft,
    guide: Guide,
    preview: Option<bridge::Preview>,
    reader: Option<Task<()>>,
    stale_timer: Option<Task<()>>,
    gate: usize,
    notice: String,
}

impl Studio {
    fn sample(&self) -> (u64, Link, Option<Frame>, Option<Instant>) {
        self.preview
            .as_ref()
            .and_then(|preview| {
                let current = preview.latest.lock().ok()?;
                let (link, frame, deadline) = current
                    .sensor
                    .view(Instant::now(), Duration::from_millis(preview.draft.stale));
                Some((current.sequence, link, frame, deadline))
            })
            .unwrap_or((0, Link::Waiting, None, None))
    }

    fn stop(&mut self) {
        self.reader = None;
        self.stale_timer = None;
        self.preview = None;
    }

    fn telemetry_changed(&mut self, cx: &mut Context<Self>) {
        if self
            .preview
            .as_ref()
            .is_some_and(|preview| preview.latest.lock().is_ok_and(|s| s.exited))
        {
            self.stop();
            self.notice =
                "Radar preview ended. Check the USB route and close other readers.".into();
            cx.notify();
            return;
        }
        let (sequence, _, frame, expires) = self.sample();
        if self
            .preview
            .as_ref()
            .is_some_and(|preview| preview.draft == self.draft)
        {
            self.guide
                .observe(sequence, frame.map(|frame| frame.presence));
        }
        self.stale_timer = expires.map(|deadline| {
            let timer = cx
                .background_executor()
                .timer(deadline.saturating_duration_since(Instant::now()));
            cx.spawn(async move |studio, cx| {
                timer.await;
                let _ = studio.update(cx, |_, cx| cx.notify());
            })
        });
        cx.notify();
    }

    fn window_changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        if (!window.is_window_active() || !window.visibility().is_visible())
            && self.preview.is_some()
        {
            self.stop();
            self.notice = "Preview stopped when Tuning was hidden or lost focus.".into();
        }
        cx.notify();
    }

    fn start(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !window.is_window_active()
            || !window.visibility().is_visible()
            || self
                .preview
                .as_ref()
                .is_some_and(|preview| preview.draft == self.draft)
        {
            return;
        }
        self.stop();
        let Some(port) = self.port.as_deref() else {
            self.notice = "Select a radar in PresSense Devices, then reopen Tuning.".into();
            return;
        };
        match bridge::Preview::start(&self.native, port, &self.draft) {
            Ok((preview, wake)) => {
                self.preview = Some(preview);
                self.guide.restart(0);
                self.notice.clear();
                self.reader = Some(cx.spawn(async move |studio, cx| {
                    while wake.recv().await.is_ok() {
                        if studio
                            .update(cx, |studio, cx| studio.telemetry_changed(cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                }));
            }
            Err(error) => self.notice = error,
        }
    }

    fn action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let running = self.preview.is_some();
        match action {
            Action::Start => self.start(window, cx),
            Action::Stop => self.stop(),
            Action::Record
                if self
                    .preview
                    .as_ref()
                    .is_some_and(|preview| preview.draft == self.draft) =>
            {
                let (seq, _, frame, _) = self.sample();
                self.guide.record(seq, frame.map(|f| f.presence));
            }
            Action::Restart => self.guide.restart(self.sample().0),
            Action::Cancel => {
                self.stop();
                self.draft = self.profile.baseline.clone();
                self.guide.restart(0);
                self.notice = "Draft discarded.".into();
            }
            Action::Reset => {
                self.draft = Draft::load(model::DEFAULT_PROFILE);
                self.guide.restart(0);
                self.notice = "Suggested defaults loaded into the draft.".into();
            }
            Action::Apply if !running => {
                self.notice = match self.profile.apply(&self.native, &self.draft) {
                    Ok(()) => {
                        "Draft saved. Reopen the main PresSense app to use these settings.".into()
                    }
                    Err(error) => error,
                };
            }
            Action::Absence(delta) => {
                self.draft.absence = self
                    .draft
                    .absence
                    .saturating_add_signed(delta)
                    .clamp(1000, 3_600_000);
            }
            Action::Return(delta) => {
                self.draft.return_delay = self
                    .draft
                    .return_delay
                    .saturating_add_signed(delta)
                    .min((self.draft.stale - 1).min(2000));
            }
            Action::Hysteresis(delta) => {
                self.draft.hysteresis = self.draft.hysteresis.saturating_add_signed(delta).min(30);
            }
            Action::Gate(index) => self.gate = index,
            Action::Threshold { still, delta } => {
                let bank = if still {
                    &mut self.draft.still
                } else {
                    &mut self.draft.motion
                };
                bank[self.gate] = (i32::from(bank[self.gate]) + delta).clamp(0, 100) as u8;
            }
            Action::ReducedMotion => self.draft.reduced_motion = !self.draft.reduced_motion,
            _ => {}
        }
        cx.notify();
    }
}

fn button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    enabled: bool,
    primary: bool,
    action: Action,
    cx: &Context<Studio>,
) -> impl IntoElement {
    let label = label.into();
    let control = div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .rounded_md()
        .px_3()
        .py_2()
        .bg(rgb(if primary && enabled { MINT } else { 0x2a3b4e }))
        .text_color(rgb(if primary && enabled {
            BACK
        } else if enabled {
            TEXT
        } else {
            MUTED
        }))
        .child(label);
    if enabled {
        control
            .focusable()
            .tab_index(0)
            .cursor_pointer()
            .hover(|s| s.opacity(0.89))
            .focus(|s| s.border_1().border_color(rgb(MINT)))
            .on_key_down(
                cx.listener(move |app, event: &gpui::KeyDownEvent, window, cx| {
                    if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        app.action(action, window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .on_click(cx.listener(move |app, _, window, cx| app.action(action, window, cx)))
    } else {
        control.opacity(0.6)
    }
}

fn card() -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(rgb(0x2a3b4e))
        .bg(rgb(PANEL))
}

fn stepper(
    id: &'static str,
    label: &'static str,
    value: String,
    enabled: bool,
    down: Action,
    up: Action,
    cx: &Context<Studio>,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_2()
        .child(div().text_color(rgb(MUTED)).child(label))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(button((id, 0_u32), "−", enabled, false, down, cx))
                .child(div().min_w(px(64.)).text_center().child(value))
                .child(button((id, 1_u32), "+", enabled, false, up, cx)),
        )
}

fn signal(link: Link, frame: Option<Frame>, active: bool) -> (&'static str, &'static str, u32) {
    if !active {
        return (
            "Preview off",
            "Start a preview to inspect the saved radar.",
            MUTED,
        );
    }
    match (link, frame.map(|frame| frame.presence)) {
        (Link::Stale, _) => (
            "Signal stale",
            "Radar reports stopped. Check the cable and USB route.",
            AMBER,
        ),
        (Link::Held, _) => (
            "Session held",
            "Return to an active desktop session.",
            AMBER,
        ),
        (_, Some(Presence::Present)) => (
            "Present",
            "Fresh radar evidence meets the draft thresholds.",
            MINT,
        ),
        (_, Some(Presence::Pending)) => (
            "Absence pending",
            "Timing the gap since the last qualifying evidence.",
            AMBER,
        ),
        (_, Some(Presence::Away)) => ("Away", "The draft absence delay elapsed.", AMBER),
        (Link::Validating | Link::Tracking, _) => (
            "Waiting for evidence",
            "The radar is connected. A fresh qualifying report is needed.",
            MUTED,
        ),
        _ => (
            "Waiting for radar",
            "Check the saved port and close other apps that own it.",
            AMBER,
        ),
    }
}

impl Render for Studio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wide = window.viewport_size().width >= px(820.);
        let running = self.preview.is_some();
        let (seq, link, frame, _) = self.sample();
        let (state, reason, accent) = signal(link, frame, running);
        let dirty = self.draft != self.profile.baseline;
        let step = self.guide.step;
        let preview_is_current = self
            .preview
            .as_ref()
            .is_some_and(|preview| preview.draft == self.draft);
        let mut meters = div().flex().flex_wrap().gap_2();
        if let Some(frame) = frame {
            for gate in 0..9 {
                let n = u32::from(frame.motion[gate].max(frame.still[gate]));
                meters = meters.child(
                    div()
                        .w(px(42.))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .text_color(rgb(MUTED))
                        .text_size(px(12.))
                        .child(format!("{gate}"))
                        .child(
                            div()
                                .h(px(5.))
                                .w_full()
                                .rounded_md()
                                .bg(rgb(0x314357))
                                .child(div().h_full().w(px(n as f32 * 0.42)).rounded_md().bg(rgb(
                                    if frame.gate == Some(gate as u8) {
                                        MINT
                                    } else {
                                        0x618dba
                                    },
                                ))),
                        ),
                );
            }
        }

        let dashboard = card()
            .child(
                div()
                    .text_color(rgb(accent))
                    .text_size(px(30.))
                    .child(state),
            )
            .child(div().text_color(rgb(MUTED)).child(reason))
            .when_some(frame.and_then(|f| f.gate), |view, gate| {
                view.child(format!("Strongest gate {gate}"))
            })
            .when(frame.is_some(), |view| view.child(meters))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(button(
                        "start",
                        if running {
                            "Test changed draft"
                        } else {
                            "Start radar preview"
                        },
                        !preview_is_current && self.port.is_some(),
                        true,
                        Action::Start,
                        cx,
                    ))
                    .child(button(
                        "stop",
                        "Stop preview",
                        running,
                        false,
                        Action::Stop,
                        cx,
                    )),
            )
            .when(!self.port.is_some(), |view| {
                view.child(
                    div()
                        .text_color(rgb(AMBER))
                        .child("Choose a serial device in PresSense Devices, then reopen Tuning."),
                )
            })
            .child(
                div()
                    .text_color(rgb(MUTED))
                    .child("Preview reads radar only. It does not control the display or camera."),
            );
        let guide = card()
            .child(div().text_size(px(20.)).child("Guided check"))
            .child(
                div().flex().flex_wrap().gap_2().children(
                    [
                        (Step::Sit, "Sit"),
                        (Step::Lean, "Lean back"),
                        (Step::Away, "Away"),
                        (Step::Return, "Return"),
                    ]
                    .map(|(item, name)| {
                        div()
                            .rounded_md()
                            .px_2()
                            .py_1()
                            .bg(rgb(if item == step { 0x266452 } else { 0x28394a }))
                            .child(name)
                    }),
                ),
            )
            .child(div().text_size(px(17.)).child(step.title()))
            .child(div().text_color(rgb(MUTED)).child(step.instruction()))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(button(
                        "record",
                        "Record step",
                        preview_is_current
                            && step != Step::Away
                            && self.guide.ready(seq, frame.map(|f| f.presence)),
                        true,
                        Action::Record,
                        cx,
                    ))
                    .child(button(
                        "restart",
                        "Restart check",
                        step != Step::Sit,
                        false,
                        Action::Restart,
                        cx,
                    )),
            );
        let mut gates = div().flex().flex_wrap().gap_1();
        for index in 0..9 {
            gates = gates.child(button(
                ("gate", index),
                index.to_string(),
                true,
                index == self.gate,
                Action::Gate(index),
                cx,
            ));
        }
        let settings = card()
            .child(div().text_size(px(20.)).child(if dirty { "Draft · unsaved" } else { "Tuning settings" }))
            .when(running && !preview_is_current, |view| view.child(div().text_color(rgb(AMBER))
                .child("Readings still reflect the previous draft. Select Test changed draft to check these settings.")))
            .child(stepper("absence", "Absence delay", format!("{:.1} s", self.draft.absence as f64 / 1000.0),
                true, Action::Absence(-500), Action::Absence(500), cx))
            .child(stepper("return", "Return debounce", format!("{} ms", self.draft.return_delay),
                true, Action::Return(-20), Action::Return(20), cx))
            .child(stepper("hyst", "Hysteresis", self.draft.hysteresis.to_string(),
                true, Action::Hysteresis(-1), Action::Hysteresis(1), cx))
            .child(gates)
            .child(stepper("motion", "Motion threshold", self.draft.motion[self.gate].to_string(),
                true, Action::Threshold { still: false, delta: -5 }, Action::Threshold { still: false, delta: 5 }, cx))
            .child(stepper("still", "Still threshold", self.draft.still[self.gate].to_string(),
                true, Action::Threshold { still: true, delta: -5 }, Action::Threshold { still: true, delta: 5 }, cx))
            .child(div().text_size(px(12.)).text_color(rgb(MUTED)).child("Zero disables that gate for the channel."))
            .child(div().flex().flex_wrap().gap_2()
                .child(button("motion-pref", if self.draft.reduced_motion { "Reduced motion on" } else { "Reduced motion off" },
                    true, false, Action::ReducedMotion, cx))
                .child(button("reset", "Reset to defaults", true, false, Action::Reset, cx))
                .child(button("cancel", "Discard draft", dirty || running, false, Action::Cancel, cx))
                .child(button("apply", "Apply draft", dirty && !running, true, Action::Apply, cx)));

        div()
            .id("presence-tuning")
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(BACK))
            .text_color(rgb(TEXT))
            .on_key_down(|event, window, cx| {
                if event.keystroke.key == "tab" {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                }
            })
            .child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(div().text_size(px(25.)).child("PresSense"))
                            .child(div().text_color(rgb(MUTED)).child("Presence tuning")),
                    )
                    .when(!self.notice.is_empty(), |view| {
                        view.child(div().text_color(rgb(AMBER)).child(self.notice.clone()))
                    })
                    .child(
                        div()
                            .flex()
                            .gap_4()
                            .when(!wide, |view| view.flex_col())
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap_4()
                                    .child(dashboard)
                                    .child(guide),
                            )
                            .child(div().flex_1().child(settings)),
                    ),
            )
    }
}

fn run(opts: Options) -> Result<(), String> {
    if opts.smoke {
        bridge::smoke(&opts.native)?;
        #[cfg(target_os = "linux")]
        {
            let folder = tempfile::tempdir().map_err(|error| error.to_string())?;
            let profile = bridge::Profile::load(folder.path().join("presence.conf"))?;
            show(Studio::new(opts.native, profile, None, String::new()), true)?;
            println!("PresSense tuning: compact GPUI layout rendered without a connected device");
        }
        println!(
            "PresSense tuning: native replay, guided stages and portable profile apply passed"
        );
        return Ok(());
    }
    if cfg!(target_os = "linux") {
        return Err("The GPUI tuning window targets Windows and macOS in this slice. The regular KDE desktop is available.".into());
    }
    let root = opts
        .root
        .or_else(|| {
            directories::ProjectDirs::from("", "", "PresSense")
                .map(|dirs| dirs.config_dir().to_path_buf())
        })
        .ok_or("Could not find the settings folder.")?;
    let profile = bridge::Profile::load(root.join("presence.conf"))?;
    let (port, notice) = match bridge::saved_port(&root) {
        Ok(port) => (port, String::new()),
        Err(error) => (None, error),
    };
    show(Studio::new(opts.native, profile, port, notice), false)
}

impl Studio {
    fn new(
        native: PathBuf,
        profile: bridge::Profile,
        port: Option<String>,
        notice: String,
    ) -> Self {
        Self {
            native,
            port,
            draft: profile.baseline.clone(),
            profile,
            guide: Guide::default(),
            preview: None,
            reader: None,
            stale_timer: None,
            notice,
            gate: 2,
        }
    }
}

fn show(studio: Studio, layout_only: bool) -> Result<(), String> {
    let error = std::rc::Rc::new(std::cell::RefCell::new(None));
    let startup_error = error.clone();
    let app = if layout_only {
        gpui_platform::headless()
    } else {
        gpui_platform::application()
    };
    app.run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let width = if layout_only { 480. } else { 900. };
        let bounds = Bounds::centered(None, size(px(width), px(710.)), cx);
        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("PresSense Tuning".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx: &mut Context<Studio>| {
                    cx.observe_window_activation(window, |studio, window, cx| {
                        studio.window_changed(window, cx);
                    })
                    .detach();
                    cx.observe_window_visibility(window, |studio, _, window, cx| {
                        studio.window_changed(window, cx);
                    })
                    .detach();
                    studio
                })
            },
        );
        cx.spawn(async move |cx| match opening.await {
            Ok(window) if layout_only => {
                let handle: gpui::AnyWindowHandle = window.into();
                let result = handle.update(cx, |_, window, cx| {
                    let _arena = window.draw(cx);
                    window.viewport_size().width > px(0.)
                });
                if !matches!(result, Ok(true)) {
                    *startup_error.borrow_mut() =
                        Some("The compact tuning window could not be drawn.".into());
                }
                cx.update(|app| app.quit());
            }
            Ok(_) => cx.update(|app| app.activate(true)),
            Err(error) => {
                *startup_error.borrow_mut() = Some(error.to_string());
                cx.update(|app| app.quit());
            }
        })
        .detach();
    });
    error.take().map_or(Ok(()), Err)
}

fn main() {
    if let Err(error) = options().and_then(|opts| opts.map(run).unwrap_or(Ok(()))) {
        eprintln!("PresSense Tuning. {error}");
        std::process::exit(1);
    }
}
