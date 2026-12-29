//! Logic-free Slint and winit window wiring (coverage-excluded, docs/testing/coverage-exclusions.md).
#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex, Once};
use std::time::{Instant, SystemTime};

use anyhow::Context;
use koma_app::artwork::{Artwork, Bin, load_picture, warn_first};
use koma_app::lifecycle::{
    QuestionBridge, StartupDriver, StartupOutcome, WORKER_JOIN_LIMIT, join_workers,
};
use koma_app::notifier::{Notifier, RenderPhase};
use koma_app::run::{Ended, SessionContext};
use koma_app::session::Session;
use koma_app::shutdown::{SHUTDOWN_LIMIT, Shutdown, Stage, start_watchdog};
use koma_app::startup::{Answer, Cause, Question, open_databases_in};
use koma_core::Redacted;
use koma_net::DiskCache;
use koma_platform::{Activation, ActivationServer};
use koma_render::{StagedPicture, wgpu};
use koma_ui::bind::{Bridge, show_restore, show_strings, show_window_buttons};
use koma_ui::chrome;
use koma_ui::focus::Scope;
use koma_ui::nav::Tab;
use koma_ui::restore::{
    RESTORE_SHEET, RestoreCause, RestoreChoice, RestorePrompt, format_restored_toast,
};
use koma_ui::shell::Event;
use koma_ui::strings::Strings;
use koma_ui::ui;
use slint::winit_030::WinitWindowAccessor;
use slint::{CloseRequestResponse, ComponentHandle, Global, RenderingState};

use crate::gpu;

type JoinedOutcome = (bool, Option<StartupOutcome>);
type SharedSession = Arc<Mutex<Option<Session>>>;
/// A picture that can be shown: the image of Slint and the texture behind it.
type Shown = (slint::Image, wgpu::Texture);
type Pictures = Artwork<StagedPicture, Shown>;
/// The artwork service, on the UI thread. None without a store of pictures.
type SharedPictures = Rc<RefCell<Option<Pictures>>>;

/// Each lets a step of showing a picture that fails be logged once.
static NO_UPLOAD_MEMORY: Once = Once::new();
static REFUSED_TEXTURE: Once = Once::new();

/// UI-thread-only state accessed from `upgrade_in_event_loop` closures (which always run on the
/// UI thread). Cleared before `window::run` drops the window.
struct UiState {
    bridge: Bridge,
    strings: Strings,
    prompt: Option<(Scope, RestorePrompt)>,
    question_bridge: Option<Arc<QuestionBridge>>,
}

thread_local! {
    static UI_STATE: RefCell<Option<UiState>> = const { RefCell::new(None) };
}

fn with_ui(f: impl FnOnce(&mut UiState)) {
    UI_STATE.with(|slot| {
        if let Some(state) = slot.borrow_mut().as_mut() {
            f(state);
        }
    });
}

/// Opens Koma's first window, runs async database start-up behind the splash, and shuts down in
/// the stage order of ADR-0066.
pub fn run(context: SessionContext<'_>) -> anyhow::Result<Ended> {
    let gpu = gpu::init()?;
    let window = ui::AppWindow::new().context("cannot create the main window")?;
    let start = Instant::now();
    let clock = move || start.elapsed();

    let question_bridge_cell: Rc<RefCell<Option<Arc<QuestionBridge>>>> =
        Rc::new(RefCell::new(None));
    let bridge = create_bridge(&window, clock, Rc::clone(&question_bridge_cell));
    let pictures = Rc::new(RefCell::new(start_pictures(
        &window,
        context.pictures,
        gpu.device.clone(),
    )));

    #[cfg(target_os = "linux")]
    follow_desktop(&window);

    let activation_cell = Rc::new(RefCell::new(start_activation_server(&window)));
    let question_bridge = wire_restore(&window, &question_bridge_cell);
    let session = Arc::new(Mutex::new(Some(context.session)));
    let driver = start_startup(
        &window,
        context.data_path,
        &question_bridge,
        Arc::clone(&session),
    )?;
    let driver_cell = Rc::new(RefCell::new(Some(driver)));
    let joined_outcome: Rc<RefCell<Option<JoinedOutcome>>> = Rc::new(RefCell::new(None));
    let pictures_done = Rc::new(Cell::new(false));
    let shutdown_clock = Rc::new(RefCell::new(None::<Instant>));

    let run_early_shutdown = make_early_shutdown(
        context.expired,
        Rc::clone(&shutdown_clock),
        Arc::clone(&question_bridge),
        Rc::clone(&activation_cell),
        Rc::clone(&driver_cell),
        Rc::clone(&joined_outcome),
        Rc::clone(&pictures),
    );
    install_notifier(
        &window,
        &driver_cell,
        gpu.device.clone(),
        Rc::clone(&pictures_done),
        upload_pictures(pictures, gpu.device.clone(), gpu.queue),
    );

    let close_early = run_early_shutdown.clone();
    window.window().on_close_requested(move || {
        close_early();
        CloseRequestResponse::HideWindow
    });

    let run_result = window.run().context("cannot run the main window");
    // Ensure stages 1 to 3 run even when the event loop exited without a close request.
    run_early_shutdown();
    // It holds the artwork service: after this only the window's hooks do, and they go with the window in stage 7,
    // before the session marker.
    drop(run_early_shutdown);
    let (joined, outcome) = joined_outcome.borrow_mut().take().unwrap_or((true, None));
    let since = shutdown_clock.borrow().unwrap_or_else(Instant::now);
    let ended = finish_shutdown(
        joined,
        outcome,
        since,
        pictures_done.replace(true),
        gpu.device,
        bridge,
        window,
        session,
    );
    run_result?;
    ended
}

fn create_bridge(
    window: &ui::AppWindow,
    clock: impl Fn() -> std::time::Duration + 'static,
    question_bridge_cell: Rc<RefCell<Option<Arc<QuestionBridge>>>>,
) -> Bridge {
    let bridge = Bridge::new(window, clock, move |event| {
        if let Event::SheetClosed(name) = event
            && name == RESTORE_SHEET
        {
            let had_prompt = UI_STATE.with(|slot| {
                slot.borrow_mut()
                    .as_mut()
                    .and_then(|state| state.prompt.take())
                    .is_some()
            });
            if had_prompt && let Some(qbridge) = question_bridge_cell.borrow().as_ref() {
                qbridge.answer(Answer::Quit);
            }
        }
    });
    let strings = Strings::english();
    show_strings(window, &strings);
    show_window_buttons(window, &chrome::button_order(None));
    ui::PageBridge::get(window).set_splash(true);
    bridge.update(|shell, now| shell.open_tab(Tab::Home, now));
    UI_STATE.with(|slot| {
        *slot.borrow_mut() = Some(UiState {
            bridge: bridge.clone(),
            strings,
            prompt: None,
            question_bridge: None,
        });
    });
    bridge
}

fn wire_restore(
    window: &ui::AppWindow,
    question_bridge_cell: &Rc<RefCell<Option<Arc<QuestionBridge>>>>,
) -> Arc<QuestionBridge> {
    let weak = window.as_weak();
    let question_bridge = Arc::new(QuestionBridge::new(move |question: Question| {
        let _ = weak.upgrade_in_event_loop(move |window| {
            with_ui(|ui| {
                if ui
                    .question_bridge
                    .as_ref()
                    .is_some_and(|bridge| bridge.is_cancelled())
                {
                    return;
                }
                let prompt = to_restore_prompt(question);
                let view = prompt.view(&ui.strings);
                ui::PageBridge::get(&window).set_splash(false);
                show_restore(&window, &view);
                let scope = ui
                    .bridge
                    .update(|shell, now| shell.open_sheet(RESTORE_SHEET, now));
                ui.prompt = Some((scope, prompt));
            });
        });
    }));
    with_ui(|ui| {
        ui.question_bridge = Some(Arc::clone(&question_bridge));
    });
    *question_bridge_cell.borrow_mut() = Some(Arc::clone(&question_bridge));

    let restore_qbridge = Arc::clone(&question_bridge);
    ui::RestoreBridge::get(window).on_acted(move |index| {
        let mut answer = None;
        with_ui(|ui| {
            let Some((scope, prompt)) = ui.prompt.take() else {
                return;
            };
            let choice = usize::try_from(index)
                .map_or(RestoreChoice::Quit, |idx| prompt.choice_for_action(idx));
            answer = Some(match choice {
                RestoreChoice::Restore => Answer::Restore,
                RestoreChoice::StartEmpty => Answer::StartEmpty,
                RestoreChoice::Quit => Answer::Quit,
            });
            ui.bridge.update(|shell, now| {
                let _ = shell.close_sheet(scope, now);
            });
        });
        if let Some(answer) = answer {
            restore_qbridge.answer(answer);
        }
    });
    question_bridge
}

fn start_startup(
    window: &ui::AppWindow,
    data_path: &Path,
    question_bridge: &Arc<QuestionBridge>,
    session: SharedSession,
) -> anyhow::Result<StartupDriver> {
    let data_path = data_path.to_path_buf();
    let check_path = data_path.clone();
    let qbridge = Arc::clone(question_bridge);
    let weak = window.as_weak();
    StartupDriver::start(
        move || match open_databases_in(&data_path, &mut |q| qbridge.ask(q)) {
            Ok(Some(opened)) => StartupOutcome::Opened(Box::new(opened)),
            Ok(None) => StartupOutcome::Quit,
            Err(error) => {
                tracing::error!(%error, "cannot open the databases");
                StartupOutcome::Failed(error)
            }
        },
        move |outcome| {
            let restored = match outcome {
                StartupOutcome::Opened(opened) => Some(opened.restored),
                StartupOutcome::Quit | StartupOutcome::Panicked | StartupOutcome::Failed(_) => None,
            };
            let _ = weak.upgrade_in_event_loop(move |window| match restored {
                Some(Some(backup)) => {
                    with_ui(|ui| {
                        let text = format_restored_toast(&ui.strings, backup.number, backup.made);
                        ui.bridge
                            .update(|shell, now| shell.show_toast(&text, None, now));
                    });
                }
                Some(None) => {}
                None => {
                    let _ = window.hide();
                }
            });
        },
        move |_opened| {
            if let Ok(guard) = session.lock()
                && let Some(session) = guard.as_ref()
            {
                session.started();
            }
            for (file, result) in koma_db::check_files(&check_path) {
                if let Err(error) = result {
                    tracing::warn!(?file, %error, "database integrity check failed");
                }
            }
        },
    )
    .context("cannot start the startup thread")
}

fn make_early_shutdown(
    expired: fn(),
    shutdown_clock: Rc<RefCell<Option<Instant>>>,
    question_bridge: Arc<QuestionBridge>,
    activation_cell: Rc<RefCell<Option<ActivationServer>>>,
    driver_cell: Rc<RefCell<Option<StartupDriver>>>,
    joined_outcome: Rc<RefCell<Option<JoinedOutcome>>>,
    pictures: SharedPictures,
) -> impl Fn() + Clone {
    let started = Rc::new(Cell::new(false));
    move || {
        if started.replace(true) {
            return;
        }
        *shutdown_clock.borrow_mut() = Some(Instant::now());
        if let Err(error) = start_watchdog(SHUTDOWN_LIMIT, expired) {
            let kind = error.kind();
            tracing::warn!(?kind, "could not start shutdown watchdog");
        }
        if let Some(pictures) = pictures.borrow().as_ref() {
            pictures.stop();
        }
        question_bridge.cancel();
        let _ = activation_cell.borrow_mut().take();
        if let Some(mut driver) = driver_cell.borrow_mut().take() {
            *joined_outcome.borrow_mut() = Some(join_workers(
                WORKER_JOIN_LIMIT,
                |limit| driver.join_within(limit),
                |limit| {
                    pictures
                        .borrow_mut()
                        .as_mut()
                        .is_none_or(|pictures| pictures.join_within(limit))
                },
            ));
        }
    }
}

/// Starts the artwork service, when there is a store of pictures. Koma goes on without it when its threads cannot be
/// started.
fn start_pictures(
    window: &ui::AppWindow,
    store: Option<DiskCache>,
    device: wgpu::Device,
) -> Option<Pictures> {
    let store = store?;
    let weak = window.as_weak();
    Artwork::start(
        move |wanted, interrupt| {
            load_picture(&store, wanted, SystemTime::now(), interrupt, |picture| {
                let staged =
                    StagedPicture::new(&device, picture.width, picture.height, &picture.rgba);
                warn_first(&NO_UPLOAD_MEMORY, "upload memory", staged)
            })
        },
        move || {
            let _ = weak.upgrade_in_event_loop(|window| window.window().request_redraw());
        },
        // Pull request 7 queues the job that brings the picture back.
        |_item| tracing::debug!("a picture is missing"),
    )
    .inspect_err(|error| {
        let kind = error.kind();
        tracing::warn!(?kind, "cannot start the artwork threads");
    })
    .ok()
}

/// The hook of the renderer that hands pictures to the frame. The service is borrowed while it runs, so what it calls
/// must not borrow it again: a model that is changed with the arrived pictures must not call back into the service.
fn upload_pictures(
    pictures: SharedPictures,
    device: wgpu::Device,
    queue: wgpu::Queue,
) -> impl FnMut(RenderPhase) + 'static {
    move |phase| {
        if let Some(pictures) = pictures.borrow_mut().as_mut() {
            let bin = pictures.bin();
            pictures.on_phase(
                phase,
                |staged| upload(&device, &queue, bin.clone(), staged),
                |retired| {
                    let textures: Vec<wgpu::Texture> =
                        retired.into_iter().map(|(_, texture)| texture).collect();
                    drop_when_drawn(&queue, bin.clone(), textures);
                },
            );
        }
    }
}

/// Records and submits the copies of one frame and wraps each texture for Slint.
fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    bin: Bin,
    staged: Vec<StagedPicture>,
) -> Vec<Option<Shown>> {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let mut buffers = Vec::with_capacity(staged.len());
    let shown = staged
        .into_iter()
        .map(|picture| {
            let (texture, buffer) = picture.record(&mut encoder);
            buffers.push(buffer);
            // A texture that Slint refuses is dropped here: wgpu keeps it for the copy, and Skia never saw it.
            let image = slint::Image::try_from(texture.clone());
            warn_first(&REFUSED_TEXTURE, "texture", image).map(|image| (image, texture))
        })
        .collect();
    queue.submit([encoder.finish()]);
    drop_when_drawn(queue, bin, buffers);
    shown
}

/// Has a worker drop the values when the GPU has finished everything that was submitted before (D13).
fn drop_when_drawn<V: Send + 'static>(queue: &wgpu::Queue, bin: Bin, values: V) {
    queue.on_submitted_work_done(move || bin.drop_later(Box::new(values)));
}

fn install_notifier(
    window: &ui::AppWindow,
    driver_cell: &Rc<RefCell<Option<StartupDriver>>>,
    device: wgpu::Device,
    pictures_done: Rc<Cell<bool>>,
    pictures: impl FnMut(RenderPhase) + 'static,
) {
    let notifier = Rc::new(RefCell::new(Notifier::new()));
    notifier.borrow_mut().register(pictures);
    let weak = window.as_weak();
    let driver_for_frame = Rc::clone(driver_cell);
    let notifier_cb = Rc::clone(&notifier);
    let installed = window.window().set_rendering_notifier(move |state, _api| {
        let phase = match state {
            RenderingState::RenderingSetup => RenderPhase::Setup,
            RenderingState::BeforeRendering => RenderPhase::BeforeRendering,
            RenderingState::AfterRendering => RenderPhase::AfterRendering,
            RenderingState::RenderingTeardown => RenderPhase::Teardown,
            _ => return,
        };
        let actions = notifier_cb.borrow_mut().on_phase(phase);
        if actions.first_frame {
            if let Some(driver) = driver_for_frame.borrow_mut().as_mut() {
                driver.signal_first_frame();
            }
            let _ =
                weak.upgrade_in_event_loop(|window| ui::PageBridge::get(&window).set_drawn(true));
        }
        if actions.teardown && !pictures_done.replace(true) {
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
        }
    });
    if installed.is_err() && notifier.borrow_mut().fallback_first_frame() {
        if let Some(driver) = driver_cell.borrow_mut().as_mut() {
            driver.signal_first_frame();
        }
        ui::PageBridge::get(window).set_drawn(true);
    }
}

#[allow(clippy::too_many_arguments)] // passes each owned resource into its shutdown stage
fn finish_shutdown(
    joined: bool,
    outcome: Option<StartupOutcome>,
    since: Instant,
    pictures_already_done: bool,
    device: wgpu::Device,
    bridge: Bridge,
    window: ui::AppWindow,
    session: SharedSession,
) -> anyhow::Result<Ended> {
    let clock = move || since.elapsed();
    let mut shutdown = Shutdown::new(SHUTDOWN_LIMIT, &clock);
    if !pictures_already_done {
        let device = device.clone();
        shutdown.on(Stage::Pictures, move |_| {
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
        });
    }
    let ended = if joined {
        match outcome {
            Some(StartupOutcome::Opened(opened)) => {
                shutdown.on(Stage::Databases, move |_| {
                    let closed = opened.databases.close();
                    tracing::info!(?closed, "databases closed");
                });
                Ok(Ended::Normally)
            }
            Some(StartupOutcome::Quit) | None => Ok(Ended::Quit),
            Some(StartupOutcome::Panicked) => {
                Err(anyhow::anyhow!("database startup worker panicked"))
            }
            Some(StartupOutcome::Failed(error)) => Err(error).context("cannot open the databases"),
        }
    } else {
        tracing::warn!("startup worker did not exit in time; keeping databases and lock");
        Ok(Ended::Unjoined)
    };
    shutdown.on(Stage::Window, move |_| {
        UI_STATE.with(|slot| {
            drop(slot.borrow_mut().take());
        });
        drop(bridge);
        drop(window);
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
    });
    if joined {
        shutdown.on(Stage::End, move |_| {
            if let Ok(mut guard) = session.lock()
                && let Some(session) = guard.take()
            {
                session.end();
            }
        });
    }
    let panicked = shutdown.run_through(Stage::End);
    tracing::info!(?panicked, "shut down");
    ended
}

fn to_restore_prompt(question: Question) -> RestorePrompt {
    RestorePrompt {
        cause: match question.cause {
            Cause::Damaged => RestoreCause::Damaged,
            Cause::Missing => RestoreCause::Missing,
        },
        can_restore: question.can_restore,
    }
}

#[cfg(target_os = "linux")]
fn follow_desktop(window: &ui::AppWindow) {
    let weak = window.as_weak();
    let watching = koma_platform::linux::watch(move |settings| {
        let _ = weak.upgrade_in_event_loop(move |window| {
            let order = chrome::button_order(settings.button_layout.as_deref());
            show_window_buttons(&window, &order);
            with_ui(|ui| {
                ui.bridge.set_reduced_motion(koma_ui::shell::reduced(
                    false,
                    settings.reduced_motion == Some(true),
                ));
            });
        });
    });
    if let Err(error) = watching {
        tracing::debug!(%error, "desktop settings watch unavailable");
    }
}

fn start_activation_server(window: &ui::AppWindow) -> Option<ActivationServer> {
    let weak = window.as_weak();
    match ActivationServer::start(move |activation: Activation| {
        let weak = weak.clone();
        let _ = weak.upgrade_in_event_loop(move |window| {
            ui::WindowBridge::get(&window).set_minimised(false);
            let token = activation.token.as_deref();
            window.window().with_winit_window(|winit_window| {
                winit_window.set_minimized(false);
                #[cfg(target_os = "linux")]
                if let Some(token) = token {
                    use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
                    if let (Ok(display), Ok(handle)) =
                        (winit_window.display_handle(), winit_window.window_handle())
                    {
                        let _ = gpu::activate_wayland_surface(display, handle, token);
                    }
                }
                let _ = token;
                winit_window.focus_window();
            });
            if let Some(file) = activation.file.as_deref() {
                let redacted = Redacted::path(file);
                tracing::info!(?redacted, "received file from second launch");
            }
        });
    }) {
        Ok(server) => Some(server),
        Err(error) => {
            tracing::debug!(%error, "activation server unavailable");
            None
        }
    }
}
