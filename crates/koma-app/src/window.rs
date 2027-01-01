//! Logic-free Slint and winit window wiring (coverage-excluded, docs/testing/coverage-exclusions.md).
#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Once};
use std::time::{Duration, Instant, SystemTime};

use anyhow::Context;
use koma_app::actions::{Action, AppState};
use koma_app::artwork::{Artwork, Bin, load_picture, warn_first};
use koma_app::damage::is_sound;
use koma_app::job_thread::JobParts;
use koma_app::lifecycle::{
    QuestionBridge, StartupDriver, StartupOutcome, close_databases, end_workers, ended_with,
    outcome_of, settle,
};
use koma_app::notifier::{Notifier, RenderPhase};
use koma_app::observe::{Observer, PhaseHook, TextureChange, TextureHook};
use koma_app::online::Online;
use koma_app::outbox::Outbox;
use koma_app::pictures::Wants;
use koma_app::run::{Ended, SessionContext};
use koma_app::session::Session;
use koma_app::shutdown::{SHUTDOWN_LIMIT, Shutdown, Stage, start_watchdog};
use koma_app::source_root::local_roots;
use koma_app::startup::{Answer, Cause, Question, open_databases_in};
use koma_app::workers::{Times, Workers};
use koma_core::Redacted;
use koma_net::DiskCache;
use koma_platform::{Activation, ActivationServer, CAN_PICK_FOLDERS};
use koma_render::{StagedPicture, wgpu};
use koma_ui::bind::{
    Bridge, show_add_files, show_confirm, show_library, show_restore, show_settings, show_strings,
    show_window_buttons,
};
use koma_ui::chrome;
use koma_ui::data::PictureRequest;
use koma_ui::focus::{Rect, Scope};
use koma_ui::nav::Tab;
use koma_ui::restore::{
    RESTORE_SHEET, RestoreCause, RestoreChoice, RestorePrompt, format_restored_toast,
};
use koma_ui::shell::Event;
use koma_ui::strings::Strings;
use koma_ui::titles::TitleKind;
use koma_ui::ui;
use slint::winit_030::WinitWindowAccessor;
use slint::{CloseRequestResponse, ComponentHandle, Global, RenderingState, Timer, TimerMode};

use crate::gpu;

type JoinedOutcome = (bool, Option<StartupOutcome>);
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
    app: AppState,
    timer: Timer,
    prompt: Option<(Scope, RestorePrompt)>,
    question_bridge: Option<Arc<QuestionBridge>>,
    start: Instant,
}

/// Shared handles executed outside `UI_STATE` borrows so callbacks never re-enter `UI_STATE`.
#[derive(Clone)]
struct Env {
    outbox: Arc<Outbox>,
    workers: Arc<Workers>,
    pictures: SharedPictures,
    /// What each page wants, at the scale of the window.
    wants: Rc<RefCell<Wants>>,
    window: slint::Weak<ui::AppWindow>,
}

thread_local! {
    static UI_STATE: RefCell<Option<UiState>> = const { RefCell::new(None) };
    static UI_ENV: RefCell<Option<Env>> = const { RefCell::new(None) };
}

fn with_ui<R>(f: impl FnOnce(&mut UiState) -> R) -> Option<R> {
    UI_STATE.with(|slot| slot.borrow_mut().as_mut().map(f))
}

fn drain_and_run(env: &Env) {
    let updates = env.outbox.take();
    let actions = with_ui(|ui| {
        let now = ui.start.elapsed();
        let strings = &ui.strings;
        let app = &mut ui.app;
        let mut out = Vec::new();
        ui.bridge.update(|shell, _| {
            out = app.on_updates(updates, shell, now, strings);
        });
        out
    })
    .unwrap_or_default();
    execute_actions(env, actions);
}

fn run_step(
    env: &Env,
    step: impl FnOnce(&mut AppState, &Bridge, Duration, &Strings) -> Vec<Action>,
) {
    let actions = with_ui(|ui| {
        let now = ui.start.elapsed();
        step(&mut ui.app, &ui.bridge, now, &ui.strings)
    })
    .unwrap_or_default();
    execute_actions(env, actions);
}

fn execute_actions(env: &Env, actions: Vec<Action>) {
    for action in actions {
        match action {
            Action::RenderFiles(scope) => {
                with_ui(|ui| {
                    ui.bridge
                        .show_files(scope, ui.app.files_page_mut(), &ui.strings);
                });
            }
            Action::RenderFolder(scope) => {
                with_ui(|ui| {
                    if let Some(page) = ui.app.folder_page_mut(scope) {
                        ui.bridge
                            .show_folder(scope, page, &ui.strings, |request| loaded(env, request));
                    }
                });
            }
            Action::RenderTitles { scope, kind } => {
                with_ui(|ui| {
                    let page = ui.app.titles_page_mut(kind);
                    ui.bridge
                        .show_titles(scope, kind, page, &ui.strings, |request| {
                            loaded(env, request)
                        });
                });
            }
            Action::Want { scope, requests } => want(env, scope, &requests),
            Action::RaiseVisible(items) => env.workers.visible(&items),
            Action::ForgetPictures { scope, titles } => {
                // The models let go of the pictures before nothing wants them.
                with_ui(|ui| ui.bridge.clear_pictures(scope, titles));
                want(env, scope, &[]);
            }
            Action::RenderLibrary => {
                if let Some(window) = env.window.upgrade() {
                    let view = with_ui(|ui| ui.app.render_library(&ui.strings, None));
                    if let Some(view) = view {
                        show_library(&window, &view);
                    }
                }
            }
            Action::RenderSettings => {
                if let Some(window) = env.window.upgrade() {
                    let view = with_ui(|ui| ui.app.render_settings());
                    if let Some(view) = view {
                        show_settings(&window, view);
                    }
                }
            }
            Action::RenderAddFiles => {
                if let Some(window) = env.window.upgrade() {
                    let view = with_ui(|ui| ui.app.render_add_files());
                    if let Some(view) = view {
                        show_add_files(&window, &view);
                    }
                }
            }
            Action::ShowConfirm(prompt) => {
                if let Some(window) = env.window.upgrade() {
                    show_confirm(&window, &prompt);
                }
            }
            Action::Change(change) => env.workers.store().change(change),
            Action::Show(view, visit) => env.workers.store().show(view, visit),
            Action::Scan(source) => env.workers.scan(source),
            Action::LookAgain(source) => env.workers.look_again(source),
            Action::ListFolder { source, wish } => env.workers.list(source, wish),
            Action::RefreshDetails => env.workers.refresh_details(),
            Action::PickFolder(title) => {
                env.workers.pick_folder(title, koma_platform::pick_folder);
            }
            Action::RetryArtwork(item) => {
                if let Some(pictures) = env.pictures.borrow_mut().as_mut() {
                    pictures.retry(item);
                }
            }
        }
    }
    reschedule_timer(env);
}

/// The picture of a request, if the artwork service has it. The borrows end here.
fn loaded(env: &Env, request: &PictureRequest) -> Option<slint::Image> {
    let id = env.wants.borrow().id(request);
    let pictures = env.pictures.borrow();
    let (image, _) = pictures.as_ref()?.picture(&id)?;
    Some(image.clone())
}

/// Tells the artwork service what the page of `scope` wants now.
fn want(env: &Env, scope: Scope, requests: &[PictureRequest]) {
    let (page, wanted) = env.wants.borrow_mut().set(scope, requests);
    if let Some(pictures) = env.pictures.borrow_mut().as_mut() {
        pictures.want(page, wanted);
    }
}

fn reschedule_timer(env: &Env) {
    let env = env.clone();
    with_ui(|ui| {
        let now = ui.start.elapsed();
        match ui.app.next_wake() {
            Some(wake) => {
                let tick_env = env.clone();
                ui.timer
                    .start(TimerMode::SingleShot, wake.saturating_sub(now), move || {
                        run_step(&tick_env, |app, bridge, now, strings| {
                            let mut out = Vec::new();
                            bridge.update(|shell, _| {
                                out = app.on_tick(shell, now, strings);
                            });
                            out
                        });
                    });
            }
            None => ui.timer.stop(),
        }
    });
}

fn make_outbox(window: &ui::AppWindow) -> Arc<Outbox> {
    let weak = window.as_weak();
    Arc::new(Outbox::new(move || {
        let _ = weak.upgrade_in_event_loop(move |_| {
            let env = UI_ENV.with(|slot| slot.borrow().clone());
            if let Some(env) = env {
                drain_and_run(&env);
            }
        });
    }))
}

/// Opens Koma's first window, runs async database start-up behind the splash, and shuts down in
/// the stage order of ADR-0066. `observer` is a measuring program's; Koma passes none.
#[allow(clippy::too_many_lines)] // the wiring of one window, in the order in which it happens
pub fn run(context: SessionContext<'_>, observer: Option<Observer>) -> anyhow::Result<Ended> {
    let (around, textures, ready) = match observer {
        Some(Observer {
            before,
            after,
            textures,
            ready,
        }) => (
            Some((before, after)),
            Some(RefCell::new(textures)),
            Some(ready),
        ),
        None => (None, None, None),
    };
    let gpu = gpu::init()?;
    let window = ui::AppWindow::new().context("cannot create the main window")?;
    let start = Instant::now();
    let clock = move || start.elapsed();

    let env_cell: Rc<RefCell<Option<Env>>> = Rc::new(RefCell::new(None));
    let question_bridge_cell: Rc<RefCell<Option<Arc<QuestionBridge>>>> =
        Rc::new(RefCell::new(None));
    let bridge = create_bridge(
        &window,
        start,
        clock,
        Rc::clone(&question_bridge_cell),
        Rc::clone(&env_cell),
    );
    let outbox = make_outbox(&window);

    let online = Arc::new(Online::new());
    let parts = JobParts::new(&online, context.answers, context.pictures.clone());
    let workers = Arc::new(Workers::new(
        Arc::clone(&outbox),
        online,
        context.data_path.to_path_buf(),
        local_roots(),
        Times::default(),
        parts,
    ));
    let pictures = Rc::new(RefCell::new(start_pictures(
        &window,
        context.pictures,
        gpu.device.clone(),
        Arc::clone(&workers),
    )));
    let env = Env {
        outbox,
        workers: Arc::clone(&workers),
        pictures: Rc::clone(&pictures),
        wants: Rc::default(),
        window: window.as_weak(),
    };
    *env_cell.borrow_mut() = Some(env.clone());
    UI_ENV.with(|slot| {
        *slot.borrow_mut() = Some(env.clone());
    });
    wire_pages(&window, &env);

    #[cfg(target_os = "linux")]
    follow_desktop(&window);

    let activation_cell = Rc::new(RefCell::new(start_activation_server(&window)));
    let question_bridge = wire_restore(&window, &question_bridge_cell, &env);
    let driver = start_startup(
        &window,
        context.data_path,
        &question_bridge,
        context.session,
        Arc::clone(&workers),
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
        pictures,
        workers,
    );
    install_notifier(
        &window,
        &driver_cell,
        gpu.device.clone(),
        Rc::clone(&pictures_done),
        around,
        upload_pictures(
            &env,
            bridge.clone(),
            gpu.device.clone(),
            gpu.queue,
            textures,
        ),
    );

    let close_early = run_early_shutdown.clone();
    window.window().on_close_requested(move || {
        close_early();
        CloseRequestResponse::HideWindow
    });

    if let Some(ready) = ready {
        ready(&window, &bridge, &gpu.device);
    }
    let run_result = window.run().context("cannot run the main window");
    // Ensure stages 1 to 3 run even when the event loop exited without a close request.
    run_early_shutdown();
    // It holds the artwork service. The window's hooks, `env` and `env_cell` still do: the hooks go with the window in
    // stage 7, the other two when this function returns, which is before the session marker goes.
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
    );
    ended_with(run_result, ended)
}

fn create_bridge(
    window: &ui::AppWindow,
    start: Instant,
    clock: impl Fn() -> Duration + 'static,
    question_bridge_cell: Rc<RefCell<Option<Arc<QuestionBridge>>>>,
    env_cell: Rc<RefCell<Option<Env>>>,
) -> Bridge {
    let bridge = Bridge::new(window, clock, move |event| {
        if let Event::SheetClosed(name) = &event
            && name == RESTORE_SHEET
        {
            let had_prompt = with_ui(|state| state.prompt.take().is_some()).unwrap_or(false);
            if had_prompt && let Some(qbridge) = question_bridge_cell.borrow().as_ref() {
                qbridge.answer(Answer::Quit);
            }
        }
        let env = env_cell.borrow().clone();
        if let Some(env) = env {
            let page_changed = matches!(event, Event::PageChanged);
            run_step(&env, |app, bridge, now, strings| {
                let mut out = Vec::new();
                bridge.update(|shell, _| {
                    out = app.on_event(event, shell, now, strings);
                });
                out
            });
            if page_changed {
                drain_and_run(&env);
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
            app: AppState::new(CAN_PICK_FOLDERS),
            timer: Timer::default(),
            prompt: None,
            question_bridge: None,
            start,
        });
    });
    bridge
}

fn wire_pages(window: &ui::AppWindow, env: &Env) {
    let files_env = env.clone();
    ui::FilesBridge::get(window).on_chosen(move |scope, node| {
        run_step(&files_env, |app, bridge, now, strings| {
            let mut out = Vec::new();
            bridge.update(|shell, _| {
                out = app.on_files_chosen(Scope(scope), &node, shell, now, strings);
            });
            out
        });
    });

    let titles_env = env.clone();
    ui::FilesBridge::get(window).on_titles_visible(move |scope, first, end| {
        let place = |place: i32| usize::try_from(place).unwrap_or(0);
        run_step(&titles_env, |app, _, _, _| {
            app.on_folder_titles_visible(Scope(scope), place(first), place(end))
        });
    });

    wire_titles(window, env);

    let lib_env = env.clone();
    ui::LibraryBridge::get(window).on_chosen(move |_scope, node| {
        run_step(&lib_env, |app, bridge, now, strings| {
            let mut out = Vec::new();
            bridge.update(|shell, _| {
                out = app.on_library_chosen(&node, shell, now, strings);
            });
            out
        });
    });

    let settings_env = env.clone();
    ui::SettingsBridge::get(window).on_offline_toggled(move |offline| {
        run_step(&settings_env, |app, _, _, _| {
            app.on_offline_toggled(offline)
        });
    });

    let confirm_env = env.clone();
    ui::ConfirmBridge::get(window).on_acted(move |index| {
        let idx = usize::try_from(index).unwrap_or(0);
        run_step(&confirm_env, |app, bridge, now, _| {
            let mut out = Vec::new();
            bridge.update(|shell, _| {
                out = app.on_confirm_acted(idx, shell, now);
            });
            out
        });
    });

    let notice_env = env.clone();
    ui::NoticeBridge::get(window).on_acted(move |index| {
        let idx = usize::try_from(index).unwrap_or(1);
        run_step(&notice_env, |app, bridge, now, _| {
            let mut out = Vec::new();
            bridge.update(|shell, _| {
                out = app.on_notice_acted(idx, shell, now);
            });
            out
        });
    });

    let pick_env = env.clone();
    ui::AddFilesBridge::get(window).on_choose_folder(move || {
        run_step(&pick_env, |app, _, _, strings| {
            app.on_add_files_choose(strings)
        });
    });

    let name_env = env.clone();
    ui::AddFilesBridge::get(window).on_name_edited(move |name| {
        run_step(&name_env, |app, _, _, _| app.on_add_files_name(name.into()));
    });

    let add_env = env.clone();
    ui::AddFilesBridge::get(window).on_acted(move |index| {
        let idx = usize::try_from(index).unwrap_or(0);
        run_step(&add_env, |app, bridge, now, _| {
            let mut out = Vec::new();
            bridge.update(|shell, _| {
                out = app.on_add_files_acted(idx, shell, now);
            });
            out
        });
    });
}

fn wire_titles(window: &ui::AppWindow, env: &Env) {
    let bridge = ui::TitlesBridge::get(window);

    let sort_env = env.clone();
    bridge.on_open_sort(move |scope, kind, place| {
        let anchor = Rect {
            x: place.x,
            y: place.y,
            width: place.width,
            height: place.height,
        };
        run_step(&sort_env, |app, bridge, now, strings| {
            bridge.update(|shell, _| {
                let kind = title_kind(kind);
                app.on_titles_open_sort(Scope(scope), kind, anchor, shell, now, strings);
            });
            Vec::new()
        });
    });

    let chosen_env = env.clone();
    bridge.on_chosen(move |scope, kind, node| {
        run_step(&chosen_env, |app, bridge, now, _| {
            let mut out = Vec::new();
            bridge.update(|shell, _| {
                out = app.on_titles_chosen(Scope(scope), title_kind(kind), &node, shell, now);
            });
            out
        });
    });

    let visible_env = env.clone();
    bridge.on_visible(move |scope, kind, first, end| {
        let place = |place: i32| usize::try_from(place).unwrap_or(0);
        run_step(&visible_env, |app, _, _, _| {
            app.on_titles_visible(Scope(scope), title_kind(kind), place(first), place(end))
        });
    });
}

fn title_kind(kind: ui::TitleKindUi) -> TitleKind {
    match kind {
        ui::TitleKindUi::Films => TitleKind::Film,
        ui::TitleKindUi::Shows => TitleKind::Show,
    }
}

fn wire_restore(
    window: &ui::AppWindow,
    question_bridge_cell: &Rc<RefCell<Option<Arc<QuestionBridge>>>>,
    env: &Env,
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
    let restore_env = env.clone();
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
        run_step(&restore_env, |app, bridge, now, strings| {
            let mut out = Vec::new();
            bridge.update(|shell, _| {
                let closed = Event::SheetClosed(RESTORE_SHEET.to_owned());
                out = app.on_event(closed, shell, now, strings);
            });
            out
        });
    });
    question_bridge
}

fn start_startup(
    window: &ui::AppWindow,
    data_path: &Path,
    question_bridge: &Arc<QuestionBridge>,
    session: Arc<Session>,
    workers: Arc<Workers>,
) -> anyhow::Result<StartupDriver> {
    let data_path = data_path.to_path_buf();
    let check_path = data_path.clone();
    let checker = Arc::clone(&workers);
    let qbridge = Arc::clone(question_bridge);
    let weak = window.as_weak();
    StartupDriver::start(
        move || {
            let opened = open_databases_in(&data_path, &mut |q| qbridge.ask(q));
            outcome_of(opened, &|databases| workers.databases_open(databases))
        },
        move |outcome| {
            let restored = match outcome {
                StartupOutcome::Opened(opened) => Some(opened.restored),
                StartupOutcome::Quit
                | StartupOutcome::Panicked
                | StartupOutcome::Failed(_)
                | StartupOutcome::NoStore(_) => None,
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
            session.started();
            checker.first_frame_drawn(is_sound(&koma_db::check_files(&check_path)));
        },
    )
    .context("cannot start the startup thread")
}

#[allow(clippy::too_many_arguments)] // passes each owned resource into the closure that ends it
fn make_early_shutdown(
    expired: fn(),
    shutdown_clock: Rc<RefCell<Option<Instant>>>,
    question_bridge: Arc<QuestionBridge>,
    activation_cell: Rc<RefCell<Option<ActivationServer>>>,
    driver_cell: Rc<RefCell<Option<StartupDriver>>>,
    joined_outcome: Rc<RefCell<Option<JoinedOutcome>>>,
    pictures: SharedPictures,
    workers: Arc<Workers>,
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
        let _ = activation_cell.borrow_mut().take();
        if let Some(mut driver) = driver_cell.borrow_mut().take() {
            *joined_outcome.borrow_mut() = Some(end_workers(
                &workers,
                &question_bridge,
                &mut driver,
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
    workers: Arc<Workers>,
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
        move |item| workers.picture_missing(item),
    )
    .inspect_err(|error| {
        let kind = error.kind();
        tracing::warn!(?kind, "cannot start the artwork threads");
    })
    .ok()
}

/// The hook of the renderer that hands pictures to the frame and then to the rows that show them. A frame can be drawn
/// at any time, so it does not borrow `UI_STATE`: it has the bridge for itself, and the models are changed after the
/// service is let go.
fn upload_pictures(
    env: &Env,
    bridge: Bridge,
    device: wgpu::Device,
    queue: wgpu::Queue,
    // In a cell, as both closures of the artwork service tell it; they never run inside one another.
    observer: Option<RefCell<TextureHook>>,
) -> impl FnMut(RenderPhase) + 'static {
    // Only what the hook uses. The whole of `env` still lives as long as the window, as the bridge's event callback
    // holds it; it holds the window weakly, so this is no cycle.
    let (pictures, wants) = (Rc::clone(&env.pictures), Rc::clone(&env.wants));
    let window = env.window.clone();
    // Made once: each call makes a new one, and a frame must not allocate.
    let bin = env.pictures.borrow().as_ref().map(Artwork::bin);
    move |phase| {
        if phase == RenderPhase::BeforeRendering {
            follow_scale(&window, &wants);
        }
        let mut arrived = Vec::new();
        if let (Some(pictures), Some(bin)) = (pictures.borrow_mut().as_mut(), &bin) {
            let tell = |change: TextureChange| {
                if let Some(observer) = &observer {
                    (observer.borrow_mut())(change);
                }
            };
            arrived = pictures.on_phase(
                phase,
                |staged| {
                    let shown = upload(&device, &queue, bin.clone(), staged);
                    for (_, texture) in shown.iter().flatten() {
                        tell(TextureChange::Shown {
                            width: texture.width(),
                        });
                    }
                    shown
                },
                |retired| {
                    let textures: Vec<wgpu::Texture> =
                        retired.into_iter().map(|(_, texture)| texture).collect();
                    for texture in &textures {
                        tell(TextureChange::Retired {
                            width: texture.width(),
                        });
                    }
                    drop_when_drawn(&queue, bin.clone(), textures);
                },
            );
        }
        if arrived.is_empty() {
            return;
        }
        let shown: Vec<(PictureRequest, slint::Image)> = {
            let pictures = pictures.borrow();
            let wanted = wants.borrow().arrived(&arrived);
            wanted
                .into_iter()
                .filter_map(|(id, request)| {
                    let (image, _) = pictures.as_ref()?.picture(&id)?;
                    Some((request, image.clone()))
                })
                .collect()
        };
        bridge.apply_pictures(&shown);
    }
}

/// When the window has another scale, every page is drawn again and wants its pictures at the new size, after this
/// frame.
fn follow_scale(weak: &slint::Weak<ui::AppWindow>, wants: &RefCell<Wants>) {
    let Some(window) = weak.upgrade() else {
        return;
    };
    if wants.borrow_mut().rescale(window.window().scale_factor()) {
        let _ = weak.upgrade_in_event_loop(|_| {
            let env = UI_ENV.with(|slot| slot.borrow().clone());
            if let Some(env) = env {
                run_step(&env, |app, _, _, _| app.on_scale_changed());
            }
        });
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

#[allow(clippy::too_many_arguments)] // passes each owned resource into the notifier
fn install_notifier(
    window: &ui::AppWindow,
    driver_cell: &Rc<RefCell<Option<StartupDriver>>>,
    device: wgpu::Device,
    pictures_done: Rc<Cell<bool>>,
    // The observer's hooks before and after the pictures.
    around: Option<(PhaseHook, PhaseHook)>,
    pictures: impl FnMut(RenderPhase) + 'static,
) {
    let notifier = Rc::new(RefCell::new(Notifier::new()));
    if let Some((before, after)) = around {
        notifier.borrow_mut().register(before);
        notifier.borrow_mut().register(pictures);
        notifier.borrow_mut().register(after);
    } else {
        notifier.borrow_mut().register(pictures);
    }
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
) -> anyhow::Result<Ended> {
    let clock = move || since.elapsed();
    let mut shutdown = Shutdown::new(SHUTDOWN_LIMIT, &clock);
    if !pictures_already_done {
        let device = device.clone();
        shutdown.on(Stage::Pictures, move |_| {
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
        });
    }
    let (databases, ended) = settle(joined, outcome);
    shutdown.on(Stage::Window, move |_| {
        UI_ENV.with(|slot| {
            drop(slot.borrow_mut().take());
        });
        UI_STATE.with(|slot| {
            drop(slot.borrow_mut().take());
        });
        drop(bridge);
        drop(window);
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
    });
    close_databases(&mut shutdown, databases);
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
            window.window().with_winit_window(|winit_window| {
                winit_window.set_minimized(false);
                #[cfg(target_os = "linux")]
                if let Some(token) = activation.token.as_deref() {
                    use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
                    if let (Ok(display), Ok(handle)) =
                        (winit_window.display_handle(), winit_window.window_handle())
                    {
                        let _ = gpu::activate_wayland_surface(display, handle, token);
                    }
                }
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
