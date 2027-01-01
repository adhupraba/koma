//! The theme tokens hold the values of docs/design/theme-tokens.md and follow reduced motion (ADR-0007, ADR-0016).
// Only the generated code in `probe` may contain it (ADR-0059).
#![deny(unsafe_code)]
// The helpers fail a test like the tests themselves; the token tables are long but hold no logic.
#![allow(clippy::unwrap_used, clippy::panic, clippy::too_many_lines)]

use i_slint_backend_testing::{
    MotionPreference, init_no_event_loop, mock_elapsed_time, set_motion_preference,
};
use probe::{
    Elevation, Icons, Motion, Palette, Radius, Shadow, Size, Space, TextStyle, ThemeProbe, Type,
};
use slint::{Brush, Color, ComponentHandle};
use std::time::Duration;

/// Generated Slint bindings, in a module of their own because their code does not follow Koma's lints.
#[allow(
    unsafe_code,
    clippy::all,
    clippy::pedantic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::todo
)]
mod probe {
    include!(concat!(env!("OUT_DIR"), "/theme-probe.rs"));
}

const DISPLAY: &str = "Big Shoulders Display";
const TEXT: &str = "Instrument Sans";

fn probe() -> ThemeProbe {
    init_no_event_loop();
    ThemeProbe::new().unwrap()
}

/// `0xRRGGBB` at an opacity in percent.
fn colour(rgb: u32, percent: f32) -> Color {
    Color::from_argb_encoded(0xFF00_0000 | rgb).with_alpha(percent / 100.0)
}

fn close(actual: f32, expected: f32) -> bool {
    (actual - expected).abs() < 1e-3
}

/// The colour stops of a linear gradient, with its angle.
fn gradient(brush: Brush) -> (f32, Vec<(Color, f32)>) {
    let Brush::LinearGradient(gradient) = brush else {
        panic!("not a linear gradient: {brush:?}");
    };
    let stops = gradient.stops().map(|stop| (stop.color, stop.position));
    (gradient.angle(), stops.collect())
}

/// WCAG 2.x contrast ratio of two opaque colours.
fn contrast(a: Color, b: Color) -> f64 {
    let luminance = |colour: Color| {
        let linear = |channel: u8| {
            let value = f64::from(channel) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(colour.red())
            + 0.7152 * linear(colour.green())
            + 0.0722 * linear(colour.blue())
    };
    let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
    a.max(b) / a.min(b)
}

/// A colour with alpha drawn over an opaque one, as the design computes it: mixed in sRGB.
fn over(top: Color, below: Color) -> Color {
    let alpha = f32::from(top.alpha()) / 255.0;
    let mix = |top: u8, below: u8| f32::from(top) * alpha + f32::from(below) * (1.0 - alpha);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0 to 255
    let channel = |top, below| mix(top, below).round() as u8;
    Color::from_rgb_u8(
        channel(top.red(), below.red()),
        channel(top.green(), below.green()),
        channel(top.blue(), below.blue()),
    )
}

#[test]
fn palette_holds_the_marquee_colours() {
    let probe = probe();
    let palette = probe.global::<Palette>();
    let ivory = 0xF4_E9D8;
    for (name, actual, rgb, percent) in [
        ("house", palette.get_house(), 0x1A_0F14, 100.0),
        ("room", palette.get_room(), 0x1A_0F14, 100.0),
        ("video-black", palette.get_video_black(), 0x00_0000, 100.0),
        ("velvet", palette.get_velvet(), 0x2A_1820, 100.0),
        (
            "velvet-raised",
            palette.get_velvet_raised(),
            0x3A_2230,
            100.0,
        ),
        ("velvet-high", palette.get_velvet_high(), 0x4A_2C3C, 100.0),
        ("surface-control", palette.get_surface_control(), ivory, 6.0),
        ("surface-ghost", palette.get_surface_ghost(), ivory, 8.0),
        (
            "surface-hover-row",
            palette.get_surface_hover_row(),
            ivory,
            5.0,
        ),
        (
            "surface-hover-caption",
            palette.get_surface_hover_caption(),
            ivory,
            8.0,
        ),
        (
            "surface-hover-menu",
            palette.get_surface_hover_menu(),
            ivory,
            10.0,
        ),
        (
            "surface-hover-icon",
            palette.get_surface_hover_icon(),
            ivory,
            12.0,
        ),
        (
            "surface-hover-ghost",
            palette.get_surface_hover_ghost(),
            ivory,
            14.0,
        ),
        ("caption-round", palette.get_caption_round(), ivory, 10.0),
        (
            "caption-round-hover",
            palette.get_caption_round_hover(),
            ivory,
            20.0,
        ),
        ("line", palette.get_line(), ivory, 12.0),
        ("line-strong", palette.get_line_strong(), ivory, 22.0),
        ("text-primary", palette.get_text_primary(), ivory, 100.0),
        ("text-body", palette.get_text_body(), 0xE8_DCCB, 100.0),
        (
            "text-secondary",
            palette.get_text_secondary(),
            0xB9_A796,
            100.0,
        ),
        (
            "text-tertiary",
            palette.get_text_tertiary(),
            0x8E_7D70,
            100.0,
        ),
        ("accent", palette.get_accent(), 0xE8_B04B, 100.0),
        ("accent-hover", palette.get_accent_hover(), 0xF0_BE60, 100.0),
        ("accent-deep", palette.get_accent_deep(), 0xB9_852C, 100.0),
        ("on-accent", palette.get_on_accent(), 0x2A_1408, 100.0),
        ("bulb-off", palette.get_bulb_off(), 0xE8_B04B, 18.0),
        ("positive", palette.get_positive(), 0x86_BE84, 100.0),
        ("negative", palette.get_negative(), 0xE2_705F, 100.0),
        ("focus-ring", palette.get_focus_ring(), 0xE8_B04B, 100.0),
        (
            "subtitle-white",
            palette.get_subtitle_white(),
            0xFF_FFFF,
            100.0,
        ),
        (
            "subtitle-yellow",
            palette.get_subtitle_yellow(),
            0xFF_E27A,
            100.0,
        ),
        ("subtitle-outline", palette.get_subtitle_outline(), 0, 85.0),
        ("subtitle-box", palette.get_subtitle_box(), 0x0C_0609, 75.0),
        ("glass", palette.get_glass(), 0x2A_1820, 62.0),
        ("glass-strong", palette.get_glass_strong(), 0x22_131A, 82.0),
        ("glass-bar", palette.get_glass_bar(), 0x1A_0F14, 70.0),
        ("scrim-modal", palette.get_scrim_modal(), 0x0C_0609, 62.0),
        ("wash-genre", palette.get_wash_genre(), 0x1A_0F14, 62.0),
    ] {
        assert_eq!(actual, colour(rgb, percent), "{name}");
    }
}

#[test]
fn palette_holds_the_opacity_levels() {
    let probe = probe();
    let palette = probe.global::<Palette>();
    for (name, actual, expected) in [
        ("backdrop-opacity", palette.get_backdrop_opacity(), 0.5),
        ("ambient-subtle", palette.get_ambient_subtle(), 0.3),
        ("ambient-balanced", palette.get_ambient_balanced(), 0.5),
        ("ambient-vivid", palette.get_ambient_vivid(), 0.75),
        ("ambient-max", palette.get_ambient_max(), 1.0),
    ] {
        assert!(close(actual, expected), "{name}: {actual}");
    }
}

#[test]
fn the_page_colour_is_two_fifths_artwork() {
    let probe = probe();
    let palette = probe.global::<Palette>();
    let room = palette.invoke_room_from(colour(0xFF_FFFF, 100.0));
    for (mixed, house) in [
        (room.red(), 0x1A_u8),
        (room.green(), 0x0F),
        (room.blue(), 0x14),
    ] {
        let expected = 0.4 * 255.0 + 0.6 * f32::from(house);
        assert!(
            (f32::from(mixed) - expected).abs() <= 1.0,
            "{mixed}: {expected}"
        );
    }
    palette.set_room(room);
    assert_eq!(palette.get_room(), room);
}

#[test]
fn shades_fade_to_transparent_where_the_design_says() {
    let probe = probe();
    let palette = probe.global::<Palette>();
    let room = colour(0x40_5060, 100.0);
    let player = |percent| colour(0x0A_0508, percent);
    for (name, brush, angle, start, solid_to, end) in [
        (
            "player-bottom",
            palette.get_shade_player_bottom(),
            0.0,
            player(88.0),
            None,
            0.34,
        ),
        (
            "player-top",
            palette.get_shade_player_top(),
            180.0,
            player(70.0),
            None,
            0.18,
        ),
        (
            "hero-wide",
            palette.invoke_shade_hero_wide(room),
            90.0,
            room,
            None,
            0.82,
        ),
        (
            "hero-near",
            palette.invoke_shade_hero_near(room),
            90.0,
            room.with_alpha(0.9),
            Some(0.22),
            0.64,
        ),
        (
            "hero-bottom",
            palette.invoke_shade_hero_bottom(room),
            0.0,
            room,
            None,
            0.4,
        ),
        (
            "backdrop-left",
            palette.invoke_shade_backdrop_left(room),
            90.0,
            room,
            None,
            0.55,
        ),
        (
            "backdrop-bottom",
            palette.invoke_shade_backdrop_bottom(room),
            0.0,
            room,
            None,
            0.6,
        ),
    ] {
        let (actual_angle, stops) = gradient(brush);
        assert!(close(actual_angle, angle), "{name}: {actual_angle}");
        let mut expected = vec![(start, 0.0)];
        expected.extend(solid_to.map(|position| (start, position)));
        expected.push((start.with_alpha(0.0), end));
        assert_eq!(stops.len(), expected.len(), "{name}");
        for (stop, expected) in stops.iter().zip(expected) {
            assert_eq!(stop.0, expected.0, "{name}");
            assert!(close(stop.1, expected.1), "{name}: {}", stop.1);
        }
    }
}

#[test]
fn text_colours_have_the_documented_contrast() {
    let probe = probe();
    let palette = probe.global::<Palette>();
    let (house, velvet, raised) = (
        palette.get_house(),
        palette.get_velvet(),
        palette.get_velvet_raised(),
    );
    for (name, text, background, expected) in [
        ("primary on house", palette.get_text_primary(), house, 15.59),
        (
            "primary on velvet",
            palette.get_text_primary(),
            velvet,
            14.00,
        ),
        (
            "primary on raised",
            palette.get_text_primary(),
            raised,
            12.05,
        ),
        ("body on house", palette.get_text_body(), house, 13.84),
        (
            "secondary on house",
            palette.get_text_secondary(),
            house,
            8.05,
        ),
        (
            "secondary on velvet",
            palette.get_text_secondary(),
            velvet,
            7.22,
        ),
        (
            "secondary on raised",
            palette.get_text_secondary(),
            raised,
            6.22,
        ),
        (
            "tertiary on house",
            palette.get_text_tertiary(),
            house,
            4.74,
        ),
        ("accent on house", palette.get_accent(), house, 9.57),
        ("accent on velvet", palette.get_accent(), velvet, 8.59),
        (
            "ink on accent",
            palette.get_on_accent(),
            palette.get_accent(),
            8.94,
        ),
        (
            "ink on accent hover",
            palette.get_on_accent(),
            palette.get_accent_hover(),
            10.18,
        ),
        ("positive on velvet", palette.get_positive(), velvet, 7.77),
        ("negative on velvet", palette.get_negative(), velvet, 5.37),
        (
            "secondary on control over velvet",
            palette.get_text_secondary(),
            over(palette.get_surface_control(), velvet),
            6.22,
        ),
        (
            "primary on glass over house",
            palette.get_text_primary(),
            over(palette.get_glass(), house),
            14.64,
        ),
    ] {
        let actual = contrast(text, background);
        // The design computes with exact opacities, Slint keeps them in steps of 1/255.
        let tolerance = if name.contains(" over ") { 0.05 } else { 0.01 };
        assert!((actual - expected).abs() < tolerance, "{name}: {actual:.3}");
    }
}

/// Family, size, weight, line-height factor, letter spacing in em, italic.
type Style = (&'static str, f32, i32, f32, f32, bool);

fn assert_style(name: &str, actual: &TextStyle, expected: Style) {
    let (family, size, weight, line_height, tracking, italic) = expected;
    assert_eq!(actual.family, family, "{name}");
    assert_eq!((actual.weight, actual.italic), (weight, italic), "{name}");
    assert!(close(actual.size, size), "{name}: {actual:?}");
    assert!(
        close(actual.line_height_factor, line_height),
        "{name}: {actual:?}"
    );
    assert!(
        close(actual.letter_spacing, size * tracking),
        "{name}: {actual:?}"
    );
}

#[test]
fn text_styles_follow_the_type_scale() {
    let probe = probe();
    let styles = probe.global::<Type>();
    assert_eq!(styles.get_display_family(), DISPLAY);
    assert_eq!(styles.get_text_family(), TEXT);
    for (name, actual, expected) in [
        (
            "detail-title",
            styles.get_detail_title(),
            (DISPLAY, 104.0, 900, 0.7045, 0.0, false),
        ),
        (
            "detail-title-compact",
            styles.get_detail_title_compact(),
            (DISPLAY, 84.0, 900, 0.7045, 0.0, false),
        ),
        (
            "page-title",
            styles.get_page_title(),
            (DISPLAY, 96.0, 900, 0.7045, 0.0, false),
        ),
        (
            "page-title-folder",
            styles.get_page_title_folder(),
            (DISPLAY, 80.0, 900, 0.7045, 0.0, false),
        ),
        (
            "page-title-settings",
            styles.get_page_title_settings(),
            (DISPLAY, 64.0, 900, 0.7045, 0.0, false),
        ),
        (
            "board-title",
            styles.get_board_title(),
            (DISPLAY, 76.0, 900, 0.746, 0.04, false),
        ),
        (
            "pause-title",
            styles.get_pause_title(),
            (DISPLAY, 72.0, 900, 0.7045, 0.0, false),
        ),
        (
            "poster-title",
            styles.get_poster_title(),
            (DISPLAY, 46.0, 900, 0.726, 0.0, false),
        ),
        (
            "genre",
            styles.get_genre(),
            (DISPLAY, 44.0, 900, 0.835, 0.06, false),
        ),
        (
            "stat",
            styles.get_stat(),
            (DISPLAY, 64.0, 900, 0.835, 0.0, false),
        ),
        (
            "mark",
            styles.get_mark(),
            (DISPLAY, 30.0, 900, 0.835, 0.04, false),
        ),
        (
            "search",
            styles.get_search(),
            (DISPLAY, 64.0, 700, 0.835, 0.02, false),
        ),
        (
            "pane-title",
            styles.get_pane_title(),
            (DISPLAY, 36.0, 700, 1.0, 0.0, false),
        ),
        (
            "sheet-title",
            styles.get_sheet_title(),
            (DISPLAY, 32.0, 700, 0.835, 0.0, false),
        ),
        (
            "sheet-title-side",
            styles.get_sheet_title_side(),
            (DISPLAY, 26.0, 700, 1.0, 0.0, false),
        ),
        (
            "section",
            styles.get_section(),
            (DISPLAY, 30.0, 700, 0.835, 0.01, false),
        ),
        (
            "player-title",
            styles.get_player_title(),
            (DISPLAY, 30.0, 700, 0.835, 0.02, false),
        ),
        (
            "score",
            styles.get_score(),
            (DISPLAY, 22.0, 700, 1.0, 0.02, false),
        ),
        (
            "billing",
            styles.get_billing(),
            (DISPLAY, 19.0, 300, 1.0, 0.06, false),
        ),
        (
            "billing-strong",
            styles.get_billing_strong(),
            (DISPLAY, 19.0, 700, 1.0, 0.06, false),
        ),
        (
            "body-lg",
            styles.get_body_lg(),
            (TEXT, 17.0, 400, 1.27, 0.0, false),
        ),
        (
            "body",
            styles.get_body(),
            (TEXT, 16.0, 400, 1.27, 0.0, false),
        ),
        (
            "tagline",
            styles.get_tagline(),
            (TEXT, 19.0, 400, 1.15, 0.0, true),
        ),
        (
            "button",
            styles.get_button(),
            (TEXT, 16.0, 600, 1.0, 0.0, false),
        ),
        (
            "button-small",
            styles.get_button_small(),
            (TEXT, 14.0, 600, 1.0, 0.0, false),
        ),
        ("nav", styles.get_nav(), (TEXT, 15.0, 500, 1.0, 0.0, false)),
        (
            "meta",
            styles.get_meta(),
            (TEXT, 15.0, 500, 1.0, 0.0, false),
        ),
        (
            "card-title",
            styles.get_card_title(),
            (TEXT, 15.0, 600, 1.0, 0.0, false),
        ),
        (
            "menu",
            styles.get_menu(),
            (TEXT, 14.5, 500, 1.0, 0.0, false),
        ),
        (
            "card-subtitle",
            styles.get_card_subtitle(),
            (TEXT, 13.0, 400, 1.0, 0.0, false),
        ),
        (
            "label",
            styles.get_label(),
            (TEXT, 13.0, 500, 1.0, 0.0, false),
        ),
        (
            "menu-back",
            styles.get_menu_back(),
            (TEXT, 14.5, 600, 1.0, 0.0, false),
        ),
        (
            "field",
            styles.get_field(),
            (TEXT, 15.0, 400, 1.0, 0.0, false),
        ),
        (
            "label-spec",
            styles.get_label_spec(),
            (TEXT, 12.5, 400, 1.0, 0.0, false),
        ),
        (
            "badge",
            styles.get_badge(),
            (TEXT, 12.0, 500, 1.0, 0.0, false),
        ),
        (
            "subtitle-small",
            styles.get_subtitle_small(),
            (TEXT, 24.0, 500, 1.0, 0.0, false),
        ),
        (
            "subtitle-medium",
            styles.get_subtitle_medium(),
            (TEXT, 32.0, 500, 1.0, 0.0, false),
        ),
        (
            "subtitle-large",
            styles.get_subtitle_large(),
            (TEXT, 42.0, 500, 1.0, 0.0, false),
        ),
    ] {
        assert_style(name, &actual, expected);
    }
}

#[test]
fn the_hero_title_follows_the_window_width_within_limits() {
    let probe = probe();
    let styles = probe.global::<Type>();
    for (width, size) in [(960.0, 84.0), (1200.0, 103.2), (2560.0, 132.0)] {
        let style = styles.invoke_hero_title(width);
        assert_style(
            "hero-title",
            &style,
            (DISPLAY, size, 900, 0.7045, -0.005, false),
        );
    }
}

#[test]
fn spaces_and_radii_match_the_design() {
    let probe = probe();
    let space = probe.global::<Space>();
    let radius = probe.global::<Radius>();
    for (name, actual, expected) in [
        ("page-inset", space.get_page_inset(), 48.0),
        ("row-gap", space.get_row_gap(), 52.0),
        ("head-gap", space.get_head_gap(), 24.0),
        ("page-head-gap", space.get_page_head_gap(), 36.0),
        ("page-bottom", space.get_page_bottom(), 72.0),
        ("folder-top", space.get_folder_top(), 96.0),
        ("section-top", space.get_section_top(), 28.0),
        ("section-gap", space.get_section_gap(), 18.0),
        ("note-top", space.get_note_top(), 56.0),
        ("note-sign-gap", space.get_note_sign_gap(), 2.0),
        ("note-title-height", space.get_note_title_height(), 36.0),
        ("note-actions-top", space.get_note_actions_top(), 22.0),
        ("tile-inset", space.get_tile_inset(), 18.0),
        ("status-gap", space.get_status_gap(), 8.0),
        ("list-head-gap", space.get_list_head_gap(), 8.0),
        ("tools-bottom", space.get_tools_bottom(), 4.0),
        ("list-inset", space.get_list_inset(), 12.0),
        ("list-gap", space.get_list_gap(), 20.0),
        ("list-line-gap", space.get_list_line_gap(), 4.0),
        ("row-head-gap", space.get_row_head_gap(), 16.0),
        ("page-top", space.get_page_top(), 104.0),
        ("grid-top", space.get_grid_top(), 32.0),
        ("card-gap", space.get_card_gap(), 10.0),
        ("card-line-gap", space.get_card_line_gap(), 3.0),
        ("hero-overlap", space.get_hero_overlap(), 36.0),
        ("shelf-gap", space.get_shelf_gap(), 22.0),
        ("grid-row-gap", space.get_grid_row_gap(), 30.0),
        ("grid-column-gap", space.get_grid_column_gap(), 24.0),
        ("player-inset", space.get_player_inset(), 40.0),
        ("player-top", space.get_player_top(), 26.0),
        ("player-bottom", space.get_player_bottom(), 30.0),
        ("player-gap", space.get_player_gap(), 16.0),
        ("caption-round-gap", space.get_caption_round_gap(), 10.0),
        ("caption-round-inset", space.get_caption_round_inset(), 16.0),
        ("caption-clear-flat", space.get_caption_clear_flat(), 14.0),
        ("caption-clear-round", space.get_caption_clear_round(), 22.0),
        ("mac-buttons-inset", space.get_mac_buttons_inset(), 100.0),
        ("bulb-gap", space.get_bulb_gap(), 5.0),
        ("bulb-gap-small", space.get_bulb_gap_small(), 4.0),
        ("bulb-gap-large", space.get_bulb_gap_large(), 7.0),
        ("focus-ring-offset", space.get_focus_ring_offset(), 3.0),
        ("radius print", radius.get_print(), 4.0),
        ("radius badge", radius.get_badge(), 3.0),
        ("radius field", radius.get_field(), 10.0),
        ("radius panel", radius.get_panel(), 14.0),
        ("radius sheet", radius.get_sheet(), 18.0),
        ("radius pill", radius.invoke_pill(48.0), 24.0),
    ] {
        assert!(close(actual, expected), "{name}: {actual}");
    }
}

#[test]
fn sizes_match_the_design() {
    let probe = probe();
    let size = probe.global::<Size>();
    for (name, actual, expected) in [
        (
            "hero-height, low window",
            size.invoke_hero_height(700.0),
            600.0,
        ),
        ("hero-height", size.invoke_hero_height(900.0), 720.0),
        (
            "hero-height, tall window",
            size.invoke_hero_height(1440.0),
            820.0,
        ),
        ("topbar-height", size.get_topbar_height(), 68.0),
        ("compact-width", size.get_compact_width(), 1240.0),
        ("window-min-width", size.get_window_min_width(), 960.0),
        ("window-min-height", size.get_window_min_height(), 600.0),
        ("room-wash-height", size.get_room_wash_height(), 1700.0),
        ("still-width", size.get_still_width(), 320.0),
        ("still-height", size.get_still_height(), 180.0),
        ("poster-shelf-width", size.get_poster_shelf_width(), 150.0),
        ("poster-shelf-height", size.get_poster_shelf_height(), 225.0),
        ("poster-grid-width", size.get_poster_grid_width(), 168.0),
        ("poster-grid-height", size.get_poster_grid_height(), 252.0),
        ("shelf-tile-width", size.get_shelf_tile_width(), 172.0),
        ("shelf-tile-height", size.get_shelf_tile_height(), 91.0),
        ("genre-sign-width", size.get_genre_sign_width(), 330.0),
        ("genre-sign-height", size.get_genre_sign_height(), 130.0),
        ("episode-card-width", size.get_episode_card_width(), 240.0),
        ("episode-card-height", size.get_episode_card_height(), 135.0),
        ("cast-face", size.get_cast_face(), 72.0),
        ("icon-source", size.get_icon_source(), 30.0),
        ("icon-tile", size.get_icon_tile(), 38.0),
        ("icon-note", size.get_icon_note(), 64.0),
        ("icon-list-row", size.get_icon_list_row(), 20.0),
        ("status-dot", size.get_status_dot(), 8.0),
        ("list-row-height", size.get_list_row_height(), 64.0),
        ("list-row-icon", size.get_list_row_icon(), 44.0),
        ("tile-name-height", size.get_tile_name_height(), 31.0),
        ("tile-texts-height", size.get_tile_texts_height(), 50.0),
        ("note-width", size.get_note_width(), 560.0),
        ("source-tile-width", size.get_source_tile_width(), 250.0),
        ("source-tile-height", size.get_source_tile_height(), 120.0),
        ("folder-tile-width", size.get_folder_tile_width(), 168.0),
        ("folder-tile-height", size.get_folder_tile_height(), 110.0),
        (
            "one-sheet-poster-width",
            size.get_one_sheet_poster_width(),
            380.0,
        ),
        (
            "one-sheet-poster-height",
            size.get_one_sheet_poster_height(),
            570.0,
        ),
        (
            "one-sheet-poster-compact-width",
            size.get_one_sheet_poster_compact_width(),
            300.0,
        ),
        (
            "one-sheet-poster-compact-height",
            size.get_one_sheet_poster_compact_height(),
            450.0,
        ),
        ("button-height", size.get_button_height(), 48.0),
        ("button-height-small", size.get_button_height_small(), 38.0),
        ("round-button", size.get_round_button(), 48.0),
        ("icon-button", size.get_icon_button(), 40.0),
        ("play-button", size.get_play_button(), 64.0),
        ("play-icon", size.get_play_icon(), 28.0),
        (
            "chapters-panel-width",
            size.get_chapters_panel_width(),
            380.0,
        ),
        ("scrub-preview-width", size.get_scrub_preview_width(), 256.0),
        (
            "scrub-preview-height",
            size.get_scrub_preview_height(),
            128.0,
        ),
        ("menu-width-min", size.get_menu_width_min(), 240.0),
        ("menu-width-max", size.get_menu_width_max(), 340.0),
        (
            "caption-button-width",
            size.get_caption_button_width(),
            46.0,
        ),
        (
            "caption-button-height",
            size.get_caption_button_height(),
            68.0,
        ),
        ("caption-round", size.get_caption_round(), 24.0),
        ("resize-border", size.get_resize_border(), 6.0),
        ("hairline", size.get_hairline(), 1.0),
        ("focus-ring-width", size.get_focus_ring_width(), 2.0),
        (
            "subtitle-outline-width",
            size.get_subtitle_outline_width(),
            5.0,
        ),
        ("bulb", size.get_bulb(), 7.0),
        ("bulb-small", size.get_bulb_small(), 5.0),
        ("bulb-large", size.get_bulb_large(), 10.0),
        ("bulb-corner", size.get_bulb_corner(), 9.0),
        ("bulb-frame-pitch", size.get_bulb_frame_pitch(), 15.0),
        (
            "bulb-frame-pitch-board",
            size.get_bulb_frame_pitch_board(),
            18.0,
        ),
        ("bulb-frame-stroke", size.get_bulb_frame_stroke(), 5.0),
        ("bulb-frame-halo", size.get_bulb_frame_halo(), 11.0),
    ] {
        assert!(close(actual, expected), "{name}: {actual}");
    }
    let bulbs = [
        size.get_bulb_row_hero(),
        size.get_bulb_row_still(),
        size.get_bulb_row_grid(),
        size.get_bulb_row_episode(),
        size.get_bulb_countdown(),
        size.get_bulb_splash(),
    ];
    assert_eq!(bulbs, [24, 18, 12, 16, 10, 10]);
}

#[test]
fn shadows_glows_and_blur_match_the_design() {
    let probe = probe();
    let elevation = probe.global::<Elevation>();
    let accent = colour(0xE8_B04B, 100.0);
    let assert_shadow = |name: &str, actual: Shadow, offset_y, blur, colour| {
        assert!(close(actual.offset_y, offset_y), "{name}: {actual:?}");
        assert!(close(actual.blur, blur), "{name}: {actual:?}");
        assert_eq!(actual.color, colour, "{name}");
    };
    assert_shadow(
        "poster",
        elevation.get_poster(),
        30.0,
        60.0,
        colour(0, 45.0),
    );
    assert_shadow("sheet", elevation.get_sheet(), 40.0, 100.0, colour(0, 55.0));
    // Slint draws a shadow through its panel's own opacity: 62 % for a menu and 82 % for a glass sheet.
    assert_shadow(
        "sheet-glass",
        elevation.get_sheet_glass(),
        40.0,
        100.0,
        colour(0, 55.0 / 0.82),
    );
    assert_shadow(
        "menu",
        elevation.get_menu(),
        18.0,
        40.0,
        colour(0, 45.0 / 0.62),
    );
    assert_shadow("glow-bulb", elevation.get_glow_bulb(), 0.0, 6.0, accent);
    assert_shadow(
        "glow-rotation",
        elevation.get_glow_rotation(),
        0.0,
        8.0,
        accent,
    );
    assert_shadow("glow-dot", elevation.get_glow_dot(), 0.0, 9.0, accent);
    assert!(close(elevation.get_glass_blur(), 24.0));
    assert!(close(elevation.get_glass_bar_blur(), 20.0));
}

/// Every duration that reduced motion turns off, in milliseconds.
fn durations(motion: &Motion) -> Vec<i64> {
    vec![
        motion.get_menu(),
        motion.get_artwork(),
        motion.get_hover(),
        motion.get_nav(),
        motion.get_tab(),
        motion.get_sheet(),
        motion.get_sheet_level(),
        motion.get_hud(),
        motion.get_player(),
        motion.get_hero(),
        motion.get_hero_text_out(),
        motion.get_room(),
        motion.get_hero_rotate(),
        motion.get_chase_step(),
        motion.get_chase_cycle(),
        motion.get_chase_in(),
        motion.get_chase_out(),
    ]
}

#[test]
fn reduced_motion_zeroes_every_duration_and_back() {
    let probe = probe();
    let motion = probe.global::<Motion>();
    let designed = [
        100, 100, 150, 240, 240, 260, 220, 300, 450, 700, 180, 900, 10_000, 150, 900, 135, 225,
    ];
    assert_eq!(durations(&motion), designed);
    motion.set_reduced(true);
    assert_eq!(durations(&motion), [0; 17]);
    assert_eq!(motion.get_idle(), 3000);
    motion.set_reduced(false);
    assert_eq!(durations(&motion), designed);
    assert_eq!(motion.get_idle(), 3000);
}

#[test]
fn animations_take_the_token_time_and_easing() {
    let probe = probe();
    // Slint animates only a property that was read before it changes.
    for start in [probe.get_exit(), probe.get_standard(), probe.get_page()] {
        assert!(close(start, 0.0), "{start}");
    }
    probe.set_moved(true);
    assert!(close(probe.get_page(), 0.0));
    mock_elapsed_time(Duration::from_millis(120));
    // Half-way in time: ease-in is behind, ease-out ahead, ease-out-quart nearly there.
    let (exit, standard, page) = (probe.get_exit(), probe.get_standard(), probe.get_page());
    assert!(0.0 < exit && exit < 32.0, "{exit}");
    assert!(32.0 < standard && standard < 48.0, "{standard}");
    assert!(56.0 < page && page < 64.0, "{page}");
    mock_elapsed_time(Duration::from_millis(120));
    for end in [probe.get_exit(), probe.get_standard(), probe.get_page()] {
        assert!(close(end, 64.0), "{end}");
    }
}

#[test]
fn a_zero_duration_completes_at_once() {
    let probe = probe();
    probe.global::<Motion>().set_reduced(true);
    assert!(close(probe.get_page(), 0.0));
    probe.set_moved(true);
    assert!(close(probe.get_page(), 64.0), "{}", probe.get_page());
}

#[test]
fn the_system_preference_completes_animations_at_once() {
    let probe = probe();
    set_motion_preference(MotionPreference::Reduced);
    assert!(close(probe.get_page(), 0.0));
    probe.set_moved(true);
    assert!(close(probe.get_page(), 64.0), "{}", probe.get_page());
}

#[test]
fn control_and_overlay_sizes_match_the_design() {
    let probe = probe();
    let (size, space) = (probe.global::<Size>(), probe.global::<Space>());
    let radius = probe.global::<Radius>();
    let motion = probe.global::<Motion>();
    for (name, actual, expected) in [
        ("close-button", size.get_close_button(), 36.0),
        ("segment-height", size.get_segment_height(), 32.0),
        ("switch-width", size.get_switch_width(), 44.0),
        ("switch-height", size.get_switch_height(), 26.0),
        ("switch-knob", size.get_switch_knob(), 20.0),
        ("check-box", size.get_check_box(), 22.0),
        ("check-box-line", size.get_check_box_line(), 1.5),
        ("slider-height", size.get_slider_height(), 22.0),
        ("slider-rail", size.get_slider_rail(), 3.0),
        ("slider-knob", size.get_slider_knob(), 16.0),
        ("field-height", size.get_field_height(), 44.0),
        ("menu-row", size.get_menu_row(), 40.0),
        ("toast-height", size.get_toast_height(), 52.0),
        ("sheet-height-share", size.get_sheet_height_share(), 0.86),
        ("scroll-bar", size.get_scroll_bar(), 4.0),
        ("scroll-bar-reach", size.get_scroll_bar_reach(), 14.0),
        (
            "scroll-bar-length-min",
            size.get_scroll_bar_length_min(),
            32.0,
        ),
        ("card-lift", space.get_card_lift(), 3.0),
        ("scroll-bar-inset", space.get_scroll_bar_inset(), 2.0),
        ("icon-round", size.get_icon_round(), 20.0),
        ("icon-bar", size.get_icon_bar(), 19.0),
        ("icon-menu", size.get_icon_menu(), 18.0),
        ("icon-menu-column", size.get_icon_menu_column(), 20.0),
        ("sheet-foot-top", space.get_sheet_foot_top(), 14.0),
        ("sheet-foot-bottom", space.get_sheet_foot_bottom(), 22.0),
        ("icon-field", size.get_icon_field(), 17.0),
        ("icon-button-label", size.get_icon_button_label(), 16.0),
        (
            "icon-button-label-small",
            size.get_icon_button_label_small(),
            14.0,
        ),
        ("icon-tick", size.get_icon_tick(), 15.0),
        ("icon-caption-flat", size.get_icon_caption_flat(), 15.0),
        ("icon-caption-round", size.get_icon_caption_round(), 12.0),
        ("icon-check", size.get_icon_check(), 14.0),
        ("icon-caret", size.get_icon_caret(), 13.0),
        ("icon-crumb", size.get_icon_crumb(), 15.0),
        ("button-inset", space.get_button_inset(), 26.0),
        ("button-inset-small", space.get_button_inset_small(), 18.0),
        ("button-gap", space.get_button_gap(), 10.0),
        ("button-gap-small", space.get_button_gap_small(), 8.0),
        ("thumb-inset", space.get_thumb_inset(), 3.0),
        ("segment-inset", space.get_segment_inset(), 16.0),
        ("select-inset-start", space.get_select_inset_start(), 16.0),
        ("select-inset-end", space.get_select_inset_end(), 14.0),
        ("field-inset", space.get_field_inset(), 14.0),
        ("overlay-gap", space.get_overlay_gap(), 8.0),
        ("menu-inset", space.get_menu_inset(), 6.0),
        ("menu-row-inset", space.get_menu_row_inset(), 12.0),
        ("menu-line-inset-x", space.get_menu_line_inset_x(), 8.0),
        ("menu-line-inset-y", space.get_menu_line_inset_y(), 6.0),
        ("menu-drop", space.get_menu_drop(), 4.0),
        ("menu-level-slide", space.get_menu_level_slide(), 24.0),
        ("sheet-margin", space.get_sheet_margin(), 32.0),
        ("sheet-inset", space.get_sheet_inset(), 24.0),
        ("sheet-head-top", space.get_sheet_head_top(), 22.0),
        ("sheet-head-gap", space.get_sheet_head_gap(), 14.0),
        ("sheet-head-bottom", space.get_sheet_head_bottom(), 12.0),
        ("sheet-body-top", space.get_sheet_body_top(), 8.0),
        ("toast-bottom", space.get_toast_bottom(), 36.0),
        ("toast-inset-start", space.get_toast_inset_start(), 20.0),
        ("toast-inset-end", space.get_toast_inset_end(), 10.0),
        ("toast-gap", space.get_toast_gap(), 16.0),
        ("toast-drop", space.get_toast_drop(), 12.0),
        ("tooltip-inset-x", space.get_tooltip_inset_x(), 10.0),
        ("tooltip-inset-y", space.get_tooltip_inset_y(), 6.0),
        ("bar-gap", space.get_bar_gap(), 28.0),
        ("bar-button-gap", space.get_bar_button_gap(), 10.0),
        ("bar-back-gap", space.get_bar_back_gap(), 20.0),
        ("bar-back-slide", space.get_bar_back_slide(), 8.0),
        ("bar-scroll", space.get_bar_scroll(), 24.0),
        ("tab-inset", space.get_tab_inset(), 8.0),
        ("tab-dot", size.get_tab_dot(), 6.0),
        ("tab-dot-drop", space.get_tab_dot_drop(), 4.0),
        ("shelf-inset-top", space.get_shelf_inset_top(), 6.0),
        ("shelf-inset-bottom", space.get_shelf_inset_bottom(), 12.0),
        ("splash-gap", space.get_splash_gap(), 22.0),
        ("nav-shift", motion.get_nav_shift(), 0.12),
        ("tab-dot-scale", motion.get_tab_dot_scale(), 0.4),
        ("radius check-box", radius.get_check_box(), 6.0),
        ("radius menu-row", radius.get_menu_row(), 9.0),
        ("radius tooltip", radius.get_tooltip(), 8.0),
        (
            "sheet-scale",
            probe.global::<Motion>().get_sheet_scale(),
            0.92,
        ),
        (
            "press-scale",
            probe.global::<Motion>().get_press_scale(),
            0.97,
        ),
    ] {
        assert!(close(actual, expected), "{name}: {actual}");
    }
}

#[test]
fn control_colours_match_the_design() {
    let probe = probe();
    let palette = probe.global::<Palette>();
    let ivory = 0xF4_E9D8;
    for (name, actual, rgb, percent) in [
        ("surface-round", palette.get_surface_round(), ivory, 5.0),
        (
            "surface-bar-button",
            palette.get_surface_bar_button(),
            0x1A_0F14,
            45.0,
        ),
        (
            "surface-picture-button",
            palette.get_surface_picture_button(),
            0x22_131A,
            82.0,
        ),
        (
            "surface-picture-button-hover",
            palette.get_surface_picture_button_hover(),
            0x40_3235,
            84.0,
        ),
        ("switch-off", palette.get_switch_off(), ivory, 16.0),
        ("slider-rail", palette.get_slider_rail(), ivory, 20.0),
        ("scroll-bar", palette.get_scroll_bar(), ivory, 18.0),
        ("nav-dim", palette.get_nav_dim(), 0x1A_0F14, 55.0),
        ("on-negative", palette.get_on_negative(), 0x2A_0D08, 100.0),
        (
            "on-negative-caption",
            palette.get_on_negative_caption(),
            0xFF_FFFF,
            100.0,
        ),
    ] {
        assert_eq!(actual, colour(rgb, percent), "{name}");
    }
    let knob = probe.global::<Elevation>().get_knob();
    assert!(close(knob.offset_y, 1.0) && close(knob.blur, 4.0));
    assert_eq!(knob.color, colour(0, 40.0));
    let splash = probe.global::<Type>().get_splash();
    assert_style("splash", &splash, (DISPLAY, 132.0, 900, 0.835, 0.06, false));
    let control = probe.global::<Type>().get_control();
    assert_style("control", &control, (TEXT, 14.0, 500, 1.0, 0.0, false));
}

#[test]
fn every_icon_has_a_size() {
    let probe = probe();
    let icons = probe.global::<Icons>();
    for (name, icon) in [
        ("caret-left", icons.get_caret_left()),
        ("caret-right", icons.get_caret_right()),
        ("caret-down-bold", icons.get_caret_down_bold()),
        ("check-bold", icons.get_check_bold()),
        ("check-circle-fill", icons.get_check_circle_fill()),
        ("x", icons.get_x()),
        ("x-bold", icons.get_x_bold()),
        ("minus", icons.get_minus()),
        ("square", icons.get_square()),
        ("copy", icons.get_copy()),
        ("magnifying-glass", icons.get_magnifying_glass()),
        ("dots-three", icons.get_dots_three()),
        ("gear-six", icons.get_gear_six()),
        ("books", icons.get_books()),
        ("sliders-horizontal", icons.get_sliders_horizontal()),
        ("plus", icons.get_plus()),
        ("keyboard", icons.get_keyboard()),
        ("info", icons.get_info()),
        ("squares-four", icons.get_squares_four()),
        ("list", icons.get_list()),
        ("funnel", icons.get_funnel()),
        ("tag", icons.get_tag()),
        ("play-fill", icons.get_play_fill()),
        ("pause-fill", icons.get_pause_fill()),
    ] {
        assert!(icon.size().width > 0, "{name}");
    }
    for name in [
        "gear-six",
        "books",
        "sliders-horizontal",
        "plus",
        "keyboard",
        "info",
        "funnel",
        "tag",
    ] {
        assert!(icons.invoke_named(name.into()).size().width > 0, "{name}");
    }
    assert_eq!(icons.invoke_named("unknown".into()).size().width, 0);
}

/// The timings that the mock-up and the UI spec name besides the ones of the catalogue's first version.
fn added_timings(motion: &Motion) -> [i64; 9] {
    [
        motion.get_thumb(),
        motion.get_switch(),
        motion.get_toast(),
        motion.get_menu_level(),
        motion.get_splash_step(),
        motion.get_splash_bulb(),
        motion.get_splash_lead(),
        motion.get_splash_hold(),
        motion.get_splash_out(),
    ]
}

#[test]
fn the_added_timings_follow_reduced_motion() {
    let probe = probe();
    let motion = probe.global::<Motion>();
    let kept = |motion: &Motion| (motion.get_toast_stay(), motion.get_tooltip_delay());
    let designed = [200, 180, 200, 160, 70, 120, 150, 350, 400];
    assert_eq!(added_timings(&motion), designed);
    assert_eq!(kept(&motion), (4000, 600));
    motion.set_reduced(true);
    assert_eq!(added_timings(&motion), [0; 9]);
    assert_eq!(kept(&motion), (4000, 600));
}

#[test]
fn library_add_files_and_settings_tokens_match_spec() {
    let probe = probe();
    let palette = probe.global::<Palette>();
    assert_eq!(palette.get_surface_group(), colour(0xF4_E9D8, 3.0));
    assert_eq!(palette.get_accent_tint(), colour(0xE8_B04B, 12.0));
    assert_eq!(palette.get_bulb_off_on_accent(), colour(0x2A_1408, 22.0));
    assert_eq!(palette.get_bulb_off_on_negative(), colour(0x2A_0D08, 22.0));

    let size = probe.global::<Size>();
    assert!(close(size.get_sheet_add_files_width(), 560.0));
    assert!(close(size.get_stat_width(), 300.0));
    assert!(close(size.get_group_width(), 900.0));
    assert!(close(size.get_opt_height(), 60.0));
    assert!(close(size.get_opt_icon_column(), 28.0));
    assert!(close(size.get_icon_opt(), 22.0));
    assert!(close(size.get_settings_cats_width(), 240.0));
    assert!(close(size.get_settings_cat_height(), 44.0));
    assert!(close(size.get_settings_pane_width(), 880.0));

    let space = probe.global::<Space>();
    assert!(close(space.get_stat_inset_x(), 24.0));
    assert!(close(space.get_stat_inset_y(), 22.0));
    assert!(close(space.get_stat_gap(), 18.0));
    assert!(close(space.get_opt_inset_x(), 20.0));
    assert!(close(space.get_opt_inset_y(), 14.0));
    assert!(close(space.get_opt_gap(), 16.0));
    assert!(close(space.get_lib_actions_gap(), 12.0));
    assert!(close(space.get_settings_top(), 88.0));
    assert!(close(space.get_settings_gap(), 40.0));

    let group_title = probe.global::<Type>().get_group_title();
    assert_style(
        "group-title",
        &group_title,
        (DISPLAY, 22.0, 700, 1.0, 0.0, false),
    );
}

#[test]
fn title_card_and_list_tokens_match_spec() {
    let probe = probe();
    let space = probe.global::<Space>();
    let size = probe.global::<Size>();
    let radius = probe.global::<Radius>();
    let palette = probe.global::<Palette>();
    let elevation = probe.global::<Elevation>();

    assert!(close(space.get_card_bulbs_gap(), 8.0));
    assert!(close(space.get_bulb_corner_inset(), 9.0));
    assert!(close(space.get_list_top(), 24.0));

    assert!(close(size.get_bulb_corner_ring(), 13.0));
    assert!(close(size.get_list_status_gap(), 6.0));
    assert!(close(size.get_title_row_height(), 92.0));
    assert!(close(size.get_list_poster_width(), 48.0));
    assert!(close(size.get_list_poster_height(), 72.0));
    assert!(close(size.get_poster_texts_height(), 50.0));
    assert!(close(size.get_title_list_year(), 120.0));
    assert!(close(size.get_title_list_length(), 120.0));
    assert!(close(size.get_title_list_score(), 72.0));
    assert!(close(size.get_title_list_status(), 150.0));

    assert!(close(radius.get_list_poster(), 3.0));

    let list_meta = probe.global::<Type>().get_list_meta();
    assert_style("list-meta", &list_meta, (TEXT, 14.0, 400, 1.0, 0.0, false));
    let list_score = probe.global::<Type>().get_list_score();
    assert_style(
        "list-score",
        &list_score,
        (DISPLAY, 20.0, 700, 1.0, 0.0, false),
    );

    assert_eq!(palette.get_corner_bulb_ring(), colour(0x1A_0F14, 55.0));
    let glow_corner = elevation.get_glow_corner();
    assert!(close(glow_corner.offset_y, 0.0) && close(glow_corner.blur, 10.0));
    assert_eq!(glow_corner.color, colour(0xE8_B04B, 100.0));
}
