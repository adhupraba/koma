//! Shows the shell and every component in a window with made-up content, to compare them with the mock-up by eye.
//!
//! `cargo run -p koma-ui --example gallery`
//!
//! With `--measure` it plays scenes by itself and prints their frame times: run it with `--release`. With
//! `--player PICTURE` it opens the player screen over that picture.

// `cargo test --all-targets` builds examples as tests too. Then `bind.rs` would bring its own tests along, which need
// another window. Clippy still checks this file.
#![cfg(not(test))]
// Only the generated code in `ui` may contain it (ADR-0059).
#![deny(unsafe_code)]

#[path = "../src/bind.rs"]
#[allow(dead_code, unused_imports)] // gallery uses a subset of bind's public helpers
mod bind;
#[path = "gallery/files.rs"]
mod demo;
#[path = "gallery/measure.rs"]
mod measure;
#[path = "gallery/player.rs"]
mod player_demo;
#[path = "gallery/titles.rs"]
mod titles_demo;

// What `bind.rs` finds in the crate; it connects the shell to this window instead of the interface's own.
use koma_ui::{
    add_files, chrome, confirm, data, files, focus, input, library, nav, notice, overlay, pages,
    player, restore, scroll, settings, shell, strings, titles,
};

use bind::{Bridge, show_confirm, show_strings, show_window_buttons};
use confirm::{CONFIRM_SHEET, Confirm, ConfirmPrompt};
use focus::Rect;
use koma_core::SourceId;
use nav::{Route, Tab};
use notice::{NOTICE_SHEET, Notice};
use overlay::Item;
use shell::{Anchor, Event, reduced};
use slint::wgpu_30::wgpu;
use slint::{ComponentHandle, Global, GraphicsAPI, Image, ModelRc, RenderingState, VecModel};
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;
use std::time::Instant;
use strings::Strings;

/// Generated Slint bindings, in a module of their own because their code does not follow Koma's lints. Slint reports a
/// missing edition as a deprecation; `build.rs` names none either, so the components behave here as in the interface.
#[allow(
    deprecated,
    unsafe_code,
    clippy::all,
    clippy::pedantic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::todo
)]
mod ui {
    slint::slint! {
        export * from "gallery.slint";
    }
}

fn main() -> Result<(), slint::PlatformError> {
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("skia-wgpu".into())
        .select()?;
    let measured = std::env::args().any(|argument| argument == "--measure");
    let mut arguments = std::env::args_os().skip_while(|argument| argument != "--player");
    let picture = arguments.nth(1);
    let (window, bridge) = open(!measured && picture.is_none(), picture.as_deref())?;
    #[cfg(target_os = "linux")]
    follow_desktop(&window);
    if measured {
        measure::start(&window, &bridge)?;
    } else {
        tell_first_frame(&window);
    }
    window.run()
}

/// Starts the splash once the window has drawn a frame. A window has room for one notifier, and measuring takes it; there is
/// no splash then.
fn tell_first_frame(window: &ui::AppWindow) {
    let weak = window.as_weak();
    let told = Cell::new(false);
    let notified = window.window().set_rendering_notifier(move |state, api| {
        if matches!(state, RenderingState::RenderingSetup) {
            give_pictures(&weak, api);
        }
        if matches!(state, RenderingState::AfterRendering) && !told.replace(true) {
            // The event wakes the event loop, which starts the timers. It fails only when the loop has ended.
            let _ =
                weak.upgrade_in_event_loop(|window| ui::PageBridge::get(&window).set_drawn(true));
        }
    });
    if notified.is_err() {
        ui::PageBridge::get(window).set_drawn(true);
    }
}

/// The window with its shell at the first page.
fn open(
    splash: bool,
    picture: Option<&std::ffi::OsStr>,
) -> Result<(ui::AppWindow, Bridge), slint::PlatformError> {
    let window = ui::AppWindow::new()?;
    let start = Instant::now();
    let shared = Rc::new(OnceCell::<Bridge>::new());
    let events = shared.clone();
    let titles = Rc::new(OnceCell::<titles_demo::Demo>::new());
    let titles_events = titles.clone();
    let playing = Rc::new(player_demo::Demo::default());
    let playing_events = playing.clone();
    // No notice is due until its button asks for one.
    let sheets = Rc::new(RefCell::new((Confirm::default(), Notice::new(true))));
    let closed = sheets.clone();
    let on_event = move |event| {
        if let Event::Chosen { menu, token } = &event
            && let Some(demo) = titles_events.get()
            && demo.choose(*menu, *token)
        {
            return;
        }
        if let Event::SheetClosed(name) = &event {
            let (confirm, notice) = &mut *closed.borrow_mut();
            match name.as_str() {
                CONFIRM_SHEET => confirm.closed(),
                NOTICE_SHEET => drop(notice.closed()),
                _ => {}
            }
        }
        if let Some(bridge) = events.get() {
            playing_events.follow(bridge, &event);
            follow(bridge, event);
        }
    };
    let bridge = Bridge::new(&window, move || start.elapsed(), on_event);
    // Nothing has set it before.
    let _ = shared.set(bridge.clone());
    show_strings(&window, &Strings::english());
    // Until the desktop says otherwise, which only Linux does.
    show_window_buttons(&window, &chrome::button_order(None));
    connect(&window, &bridge, &titles);
    connect_questions(&window, &bridge, &sheets);
    demo::connect(&window, &bridge);
    let _ = titles.set(titles_demo::connect(&window, &bridge));
    ui::PageBridge::get(&window).set_splash(splash);
    bridge.update(|shell, now| shell.open_tab(Tab::Home, now));
    if let Some(picture) = picture {
        playing.open(&bridge, std::path::Path::new(picture));
    }
    Ok((window, bridge))
}

/// Takes the order of the window buttons and reduced motion from the desktop, now and after each change.
#[cfg(target_os = "linux")]
fn follow_desktop(window: &ui::AppWindow) {
    let weak = window.as_weak();
    let watching = koma_platform::linux::watch(move |settings| {
        // Fails only when the event loop has ended.
        let _ = weak.upgrade_in_event_loop(move |window| {
            let order = chrome::button_order(settings.button_layout.as_deref());
            show_window_buttons(&window, &order);
            let gallery = ui::Gallery::get(&window);
            gallery.set_system_reduced(settings.reduced_motion == Some(true));
            gallery.invoke_settings_changed();
        });
    });
    // Without a thread the defaults stay.
    drop(watching);
}

/// Does what the shell leaves to its owner.
fn follow(bridge: &Bridge, event: Event) {
    let page = |route| bridge.update(|shell, now| shell.open_page(route, now));
    let sheet = |name| {
        bridge.update(|shell, now| shell.open_sheet(name, now));
    };
    let toast = |text: &str| bridge.update(|shell, now| shell.show_toast(text, None, now));
    match event {
        // The player's own events are followed in `player_demo`.
        Event::Back
        | Event::SheetClosed(_)
        | Event::PageChanged
        | Event::PageGone
        | Event::Player(_)
        | Event::ClosePlayer => {}
        Event::Search => page(Route::Search),
        Event::Settings | Event::Shortcuts => page(Route::Settings),
        Event::Library => page(Route::Library),
        Event::EditHome => sheet("Edit Home"),
        Event::AddFiles => sheet("Add files"),
        Event::About => sheet("About Koma"),
        Event::ItemMenu(target) => toast(&format!("The menu of {}", target.id)),
        Event::Chosen { token, .. } => toast(&format!("Chose item {token}")),
        Event::Undo(_) => toast("Undone"),
    }
}

fn connect(window: &ui::AppWindow, bridge: &Bridge, titles: &Rc<OnceCell<titles_demo::Demo>>) {
    let gallery = ui::Gallery::get(window);
    let shell = bridge.clone();
    gallery.on_open_film(move |key| {
        shell.update(|shell, now| shell.open_page(Route::Film(key.into()), now));
    });
    let shell = bridge.clone();
    gallery.on_open_sheet(move |name| {
        shell.update(|shell, now| shell.open_sheet(&name, now));
    });
    let shell = bridge.clone();
    gallery.on_toast(move |undo| {
        let undo = undo.then_some(1);
        shell.update(|shell, now| shell.show_toast("Marked as watched", undo, now));
    });
    let shell = bridge.clone();
    gallery.on_item_menu(move |place| {
        let anchor = Anchor {
            rect: Rect {
                x: place.x,
                y: place.y,
                width: place.width,
                height: place.height,
            },
            at_right: false,
        };
        shell.update(|shell, now| shell.open_menu(items(), anchor, now));
    });
    let shell = bridge.clone();
    let weak = window.as_weak();
    let titles = titles.clone();
    gallery.on_settings_changed(move || {
        if let Some(window) = weak.upgrade() {
            let gallery = ui::Gallery::get(&window);
            let system = gallery.get_system_reduced();
            shell.set_reduced_motion(reduced(gallery.get_reduced(), system));
            let strings = if gallery.get_pseudo() {
                Strings::pseudo()
            } else {
                Strings::english()
            };
            show_strings(&window, &strings);
            if let Some(demo) = titles.get() {
                demo.refresh();
            }
        }
    });
}

/// The confirm sheet and the first start notice, with a made-up source.
fn connect_questions(
    window: &ui::AppWindow,
    bridge: &Bridge,
    sheets: &Rc<RefCell<(Confirm, Notice)>>,
) {
    let ask = |prompt: fn(&Strings) -> ConfirmPrompt| {
        let (shell, sheets, weak) = (bridge.clone(), sheets.clone(), window.as_weak());
        move || {
            let Some(window) = weak.upgrade() else { return };
            let strings = if ui::Gallery::get(&window).get_pseudo() {
                Strings::pseudo()
            } else {
                Strings::english()
            };
            let prompt = prompt(&strings);
            if shell.update(|shell, now| sheets.borrow_mut().0.ask(&prompt, shell, now)) {
                show_confirm(&window, &prompt);
            }
        }
    };
    let gallery = ui::Gallery::get(window);
    gallery.on_ask_remove(ask(|strings| {
        ConfirmPrompt::remove_source(SourceId(7), "Travel drive", strings)
    }));
    gallery.on_ask_refresh(ask(ConfirmPrompt::refresh_details));
    let (shell, asked) = (bridge.clone(), sheets.clone());
    ui::ConfirmBridge::get(window).on_acted(move |index| {
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        let kind = shell.update(|shell, now| asked.borrow_mut().0.acted(index, shell, now));
        if let Some(kind) = kind {
            let text = format!("Confirmed: {kind:?}");
            shell.update(|shell, now| shell.show_toast(&text, None, now));
        }
    });
    let (shell, told) = (bridge.clone(), sheets.clone());
    gallery.on_show_notice(move || {
        told.borrow_mut().1 = Notice::new(false);
        shell.update(|shell, now| told.borrow_mut().1.show_if_due(shell, now));
    });
    let (shell, told) = (bridge.clone(), sheets.clone());
    ui::NoticeBridge::get(window).on_acted(move |index| {
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        let closed = shell.update(|shell, now| told.borrow_mut().1.acted(index, shell, now));
        if closed.is_some_and(|closed| closed.open_settings) {
            shell.update(|shell, now| shell.open_page(Route::Settings, now));
        }
    });
}

/// A menu with a line of every kind.
fn items() -> Vec<Item> {
    let stars = (1..=5).map(|stars| Item {
        tick: Some(stars == 4),
        ..Item::action(&format!("{stars} of 5"), 10 + stars)
    });
    vec![
        Item {
            icon: "info".to_owned(),
            hint: "Enter".to_owned(),
            ..Item::action("Details", 1)
        },
        Item::opening("Rate", stars.collect()),
        Item::separator(),
        Item {
            danger: true,
            ..Item::action("Remove from Continue watching", 2)
        },
    ]
}

/// Gives the window its pictures, once it has a graphics device.
fn give_pictures(window: &slint::Weak<ui::AppWindow>, api: &GraphicsAPI<'_>) {
    if let (Some(window), GraphicsAPI::WGPU30 { device, queue, .. }) = (window.upgrade(), api) {
        let pictures = pictures(device, queue);
        let gallery = ui::Gallery::get(&window);
        gallery.set_pictures(ModelRc::new(VecModel::from(pictures)));
        gallery.invoke_pictures_ready();
    }
}

/// Generated gradients, no artwork. They are textures, as artwork is to be: Slint converts and uploads a picture in memory
/// again for each element that shows it, in the frame that shows it first.
fn pictures(device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<Image> {
    let pairs = [
        ([0x8C, 0x3B, 0x2E], [0x2B, 0x12, 0x18]),
        ([0x2F, 0x5D, 0x62], [0x10, 0x1C, 0x2B]),
        ([0xC9, 0x8A, 0x3C], [0x4A, 0x1E, 0x24]),
        ([0x5B, 0x4B, 0x8A], [0x17, 0x12, 0x2C]),
        ([0x6B, 0x7F, 0x4E], [0x1B, 0x24, 0x18]),
    ];
    let pictures = pairs.into_iter().map(|(top, bottom)| {
        let size = wgpu::Extent3d {
            width: SIDE.into(),
            height: SIDE.into(),
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gallery picture"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            // The first two are what Slint asks for.
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let layout = wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * u32::from(SIDE)),
            rows_per_image: None,
        };
        queue.write_texture(
            texture.as_image_copy(),
            &gradient(top, bottom),
            layout,
            size,
        );
        // Its format and usage are those that Slint takes.
        Image::try_from(texture).unwrap_or_default()
    });
    pictures.collect()
}

/// The width and height of a picture.
const SIDE: u16 = 256;

/// The pixels from the top row to the bottom row, four bytes each.
fn gradient(top: [u8; 3], bottom: [u8; 3]) -> Vec<u8> {
    let rows = (0..SIDE).flat_map(|row| {
        let mix = |index: usize| {
            let (top, bottom) = (u16::from(top[index]), u16::from(bottom[index]));
            let mixed = (top * (SIDE - 1 - row) + bottom * row) / (SIDE - 1);
            u8::try_from(mixed).unwrap_or(u8::MAX)
        };
        [mix(0), mix(1), mix(2), u8::MAX].repeat(SIDE.into())
    });
    rows.collect()
}
