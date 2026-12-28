//! The bundled libass bounds what one frame can allocate (ADR-0068). Each synthetic script asks for more than a
//! bound allows; the last tests check that ordinary subtitles are not affected.

#![allow(clippy::unwrap_used)] // test code: a failed unwrap is a failed test

mod capped;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Mutex, MutexGuard, PoisonError};

use capped::capped;
use koma_subs::{Change, Frame, ImageKind, Margins, RendererConfig, Session, fonts::BUNDLED_FONTS};

/// The memory budget of one frame.
const BUDGET: u64 = 512 * 1024 * 1024;

/// A drawing that covers the whole 1920 x 1080 script.
const FULL: &str = "m 0 0 l 1920 0 1920 1080 0 1080";

/// These tests use a lot of memory, so their processes take turns.
fn serial() -> MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

fn session() -> Session {
    session_at(1920, 1080)
}

fn session_at(width: u32, height: u32) -> Session {
    let config = RendererConfig {
        width,
        height,
        storage_width: width,
        storage_height: height,
        margins: Margins::default(),
    };
    let mut session = Session::new(config, None).unwrap();
    for font in BUNDLED_FONTS {
        session.add_font(font.name, font.bytes).unwrap();
    }
    session
        .add_font("KomaTest.ttf", include_bytes!("fonts/KomaTest.ttf"))
        .unwrap();
    session
}

/// A script whose events are `(start second, end second, text)`. The `Box` style draws a background box.
fn script(events: &[(u32, u32, String)]) -> String {
    let mut script = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n\
        [V4+ Styles]\n\
        Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
        Style: Default,Instrument Sans,60,&H00FFFFFF,&H000000FF,&H00202020,&H80000000,0,0,0,0,100,100,0,0,1,2,1,2,10,10,10,1\n\
        Style: Box,Instrument Sans,60,&H00FFFFFF,&H000000FF,&H00202020,&H80000000,0,0,0,0,100,100,0,0,4,2,1,2,10,10,10,1\n\n\
        [Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
        .to_owned();
    for (start, end, text) in events {
        let (style, text) = match text.strip_prefix("Box:") {
            Some(text) => ("Box", text),
            None => ("Default", text.as_str()),
        };
        writeln!(
            script,
            "Dialogue: 0,0:00:{start:02}.00,0:00:{end:02}.00,{style},,0,0,0,,{text}"
        )
        .unwrap();
    }
    script
}

/// The bytes the frame's images show, counting a bitmap that several images share once.
fn image_bytes(frame: &Frame<'_>) -> u64 {
    let buffers: HashMap<*const u8, u64> = frame
        .images()
        .map(|image| {
            let bytes = u64::from(image.width()) * u64::from(image.height());
            (image.row(0).unwrap().as_ptr(), bytes)
        })
        .collect();
    buffers.values().sum()
}

type Drawn = Vec<(i32, i32, u32, u32, [u8; 3], u8, Vec<u8>)>;

fn drawn(session: &mut Session, time_ms: i64) -> Drawn {
    session
        .render(time_ms)
        .images()
        .map(|image| {
            let pixels = (0..image.height() as usize)
                .flat_map(|row| image.row(row).unwrap())
                .copied()
                .collect();
            (
                image.x(),
                image.y(),
                image.width(),
                image.height(),
                image.colour(),
                image.opacity(),
                pixels,
            )
        })
        .collect()
}

/// Two hundred events that each need their own full-frame buffers, from second 0 to second 1.
fn clipped(tag: &str) -> Vec<(u32, u32, String)> {
    let text = format!("{{\\an7\\pos(0,0)\\{tag}\\p1}}{FULL}");
    vec![(0, 1, text); 200]
}

#[test]
fn clipped_events_stay_within_the_frame_budget() {
    let _turn = serial();
    capped("clipped_events_stay_within_the_frame_budget", || {
        for tag in [format!("clip({FULL})"), "iclip(m 0 0 l 8 0 8 8)".to_owned()] {
            let mut session = session();
            session.load_script(&script(&clipped(&tag))).unwrap();
            for time in [0, 40] {
                let bytes = image_bytes(&session.render(time));
                assert!(bytes <= BUDGET, "{tag} at {time}: {bytes} bytes");
                assert!(bytes > BUDGET / 4, "{tag} at {time}: {bytes} bytes");
            }
        }
    });
}

#[test]
fn a_larger_picture_has_a_larger_budget() {
    let _turn = serial();
    capped("a_larger_picture_has_a_larger_budget", || {
        let mut session = session_at(3840, 2160);
        session
            .load_script(&script(&clipped(&format!("clip({FULL})"))))
            .unwrap();
        let bytes = image_bytes(&session.render(0));
        assert!(bytes > BUDGET, "{bytes} bytes");
        assert!(bytes <= 2 * BUDGET, "{bytes} bytes");
    });
}

#[test]
fn a_clip_without_room_leaves_its_event_out() {
    let _turn = serial();
    capped("a_clip_without_room_leaves_its_event_out", || {
        // Red text above events that use up the budget. Its clip is a whole picture, too large for what is left.
        let red = "\\1c&H0000FF&\\3c&H0000FF&\\4c&H0000FF&";
        let with = |tag: &str| {
            let mut events = clipped(&format!("clip({FULL})"));
            events.push((0, 1, format!("{{\\an5{red}{tag}}}Red")));
            script(&events)
        };
        let reds = |session: &mut Session| {
            session
                .render(0)
                .images()
                .filter(|image| image.colour() == [255, 0, 0])
                .count()
        };
        let mut session = session();
        // Without a clip the text fits.
        session.load_script(&with("")).unwrap();
        assert!(reds(&mut session) > 0);
        for tag in [
            "\\clip(m 0 0 l 1919 0 1919 1079 0 1079)",
            "\\iclip(m 0 0 l 1919 0 1919 1079 0 1079)",
        ] {
            session.load_script(&with(tag)).unwrap();
            assert_eq!(reds(&mut session), 0, "{tag} was not applied");
        }
    });
}

#[test]
fn a_background_box_has_the_shadow_kind() {
    let _turn = serial();
    capped("a_background_box_has_the_shadow_kind", || {
        let mut session = session();
        session
            .load_script(&script(&[(0, 1, "Box:{\\shad0}Boxed".to_owned())]))
            .unwrap();
        // libass 0.17.5 left the box's kind unset. A box style draws no other shadow.
        let shadows = session
            .render(0)
            .images()
            .filter(|image| image.kind() == ImageKind::Shadow)
            .count();
        assert_eq!(shadows, 1);
    });
}

#[test]
fn background_boxes_stay_within_the_frame_budget() {
    let _turn = serial();
    capped("background_boxes_stay_within_the_frame_budget", || {
        let mut session = session();
        let events = vec![(0, 1, format!("Box:{{\\an7\\pos(0,0)\\p1}}{FULL}")); 400];
        session.load_script(&script(&events)).unwrap();
        let bytes = image_bytes(&session.render(0));
        assert!(bytes <= BUDGET, "{bytes} bytes");
        assert!(bytes > BUDGET / 4, "{bytes} bytes");
    });
}

/// One square glyph of the test font, its side four fifths of `size`.
fn square(size: u32, tags: &str) -> String {
    script(&[(
        0,
        1,
        format!("{{\\an5\\pos(960,540)\\fnKoma Test\\bord0\\shad0\\fs{size}{tags}}}A"),
    )])
}

#[test]
fn a_glyph_over_the_budget_is_skipped() {
    let _turn = serial();
    capped("a_glyph_over_the_budget_is_skipped", || {
        let mut session = session();
        session.load_script(&square(1000, "")).unwrap();
        assert!(image_bytes(&session.render(0)) > 0);
        // 50000: the glyph alone is over the budget. 21000: the glyph fits, what is made from it does not.
        for size in [50_000, 21_000] {
            session.load_script(&square(size, "")).unwrap();
            assert_eq!(session.render(0).images().count(), 0, "size {size}");
        }
    });
}

#[test]
fn blur_counts_its_padding_and_working_buffer() {
    let _turn = serial();
    capped("blur_counts_its_padding_and_working_buffer", || {
        let mut session = session();
        // The working buffer is four bytes a pixel of the padded bitmap: at 9000 it all still fits.
        session.load_script(&square(9000, "\\blur100")).unwrap();
        assert!(image_bytes(&session.render(0)) > 0);
        // At 12000 the bitmaps fit on their own, but not with the padding and the buffer.
        session.load_script(&square(12_000, "")).unwrap();
        assert!(image_bytes(&session.render(0)) > 0);
        session.load_script(&square(12_000, "\\blur100")).unwrap();
        assert_eq!(session.render(0).images().count(), 0);
    });
}

#[test]
fn a_frame_asking_for_too_many_fonts_leaves_the_next_one_whole() {
    let _turn = serial();
    capped(
        "a_frame_asking_for_too_many_fonts_leaves_the_next_one_whole",
        || {
            // Every weight is another font.
            let weights = |from: u32, count: u32| {
                let text = (from..from + count).fold(String::new(), |mut text, weight| {
                    write!(text, "{{\\fnKoma Test\\b{}}}A", 101 + weight).unwrap();
                    text
                });
                script(&[(0, 1, text)])
            };
            let mut session = session();
            session.load_script(&weights(0, 100)).unwrap();
            assert!(session.render(0).images().count() > 0);
            session.load_script(&weights(0, 200)).unwrap();
            assert_eq!(session.render(0).images().count(), 0);
            // Fonts not seen before draw only if the earlier ones were let go.
            session.load_script(&weights(300, 100)).unwrap();
            assert!(session.render(0).images().count() > 0);
        },
    );
}

// Passes on unpatched libass, which has no budget: it guards the emptying of the caches after a refusal.
#[test]
fn a_frame_over_budget_leaves_nothing_blank_behind() {
    let _turn = serial();
    capped("a_frame_over_budget_leaves_nothing_blank_behind", || {
        let large = "{\\an5\\pos(960,540)\\fnKoma Test\\fs1500\\bord0\\shad0}A".to_owned();
        let mut events = clipped(&format!("clip({FULL})"));
        events.push((0, 3, large.clone()));
        let mut fresh = session();
        fresh.load_script(&script(&[(0, 3, large)])).unwrap();
        let expected = drawn(&mut fresh, 2000);
        assert!(!expected.is_empty());

        let mut session = session();
        session.load_script(&script(&events)).unwrap();
        assert!(session.render(0).images().count() > 0);
        // The large glyph found no room at second 0; on its own it must be drawn.
        assert!(
            drawn(&mut session, 2000) == expected,
            "the large glyph is missing or different"
        );
    });
}

// Passes on unpatched libass: it guards the change report when the previous images are let go early.
#[test]
fn a_frame_after_one_over_budget_reports_its_change() {
    let _turn = serial();
    capped("a_frame_after_one_over_budget_reports_its_change", || {
        let mut session = session();
        session
            .load_script(&script(&clipped(&format!("clip({FULL})"))))
            .unwrap();
        assert!(session.render(0).images().count() > 0);
        let frame = session.render(5000);
        assert_eq!(frame.images().count(), 0);
        assert_eq!(frame.change(), Change::Content);
        assert_eq!(session.render(5040).change(), Change::None);
    });
}

#[test]
fn an_event_of_too_many_glyphs_is_left_out() {
    let _turn = serial();
    capped("an_event_of_too_many_glyphs_is_left_out", || {
        let ordinary = (0, 1, "{\\an8}Ordinary".to_owned());
        let with_long = |count: usize| script(&[(0, 1, "a".repeat(count)), ordinary.clone()]);
        let mut session = session();
        session
            .load_script(&script(std::slice::from_ref(&ordinary)))
            .unwrap();
        let alone = drawn(&mut session, 0);
        session.load_script(&with_long(65_536)).unwrap();
        assert!(session.render(0).images().count() > alone.len());
        session.load_script(&with_long(65_537)).unwrap();
        assert!(drawn(&mut session, 0) == alone, "the long event was drawn");
    });
}

#[test]
fn images_count_against_the_frame_budget() {
    let _turn = serial();
    capped("images_count_against_the_frame_budget", || {
        // An inverse clip and a karaoke edge cut every glyph into several images.
        // The test font's glyph advances 16 pixels at this size, so the spacing piles them all up.
        let tags = "{\\q2\\an7\\pos(900,500)\\fnKoma Test\\fs20\\fsp-16.015625\\iclip(914,515,915,516)\\bord2\\shad2}";
        let text = format!("{tags}{}", "{\\kf1}A".repeat(60_000));
        let mut session = session();
        session
            .load_script(&script(&vec![(0, 1, text); 10]))
            .unwrap();
        let count = session.render(0).images().count();
        assert!((1_000_000..6_000_000).contains(&count), "{count} images");
    });
}

#[test]
fn extreme_blur_scale_stays_bounded() {
    let _turn = serial();
    capped("extreme_blur_scale_stays_bounded", || {
        let extreme = "[Script Info]\nScriptType: v4.00+\nPlayResX: 320\nPlayResY: 2\nLayoutResX: 1\nLayoutResY: 1\n\n\
            [V4+ Styles]\n\
            Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
            Style: Default,Instrument Sans,24,&H00FFFFFF,&H000000FF,&H00202020,&H80000000,0,0,0,0,100,100,0,0,1,2,1,2,10,10,10,1\n\n\
            [Events]\n\
            Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
            Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\blur100}Scaled blur\n";
        let mut session = session();
        session.load_script(extreme).unwrap();
        let bytes = image_bytes(&session.render(0));
        assert!(bytes <= BUDGET, "{bytes} bytes");
        session
            .load_script(&script(&[(0, 1, "Ordinary".to_owned())]))
            .unwrap();
        assert!(session.render(0).images().count() > 0);
    });
}

// Passes on unpatched libass but for the box kind: it guards ordinary subtitles against the patch.
#[test]
fn ordinary_subtitles_draw_the_same_after_a_frame_over_budget() {
    let _turn = serial();
    capped(
        "ordinary_subtitles_draw_the_same_after_a_frame_over_budget",
        || {
            let ordinary = script(&[
                (0, 1, "Plain text with outline and shadow".to_owned()),
                (0, 1, "{\\an8\\blur3\\b1}Blurred and bold".to_owned()),
                (0, 1, "{\\an4\\be2\\i1}Soft edges".to_owned()),
                (0, 1, "{\\an6\\clip(0,0,1800,540)}Rectangle clip".to_owned()),
                (0, 1, format!("{{\\an7\\clip({FULL})}}Vector clip")),
                (
                    0,
                    1,
                    "{\\an9\\iclip(m 0 0 l 1800 0 1800 60)}Inverse clip".to_owned(),
                ),
                (0, 1, "{\\an5\\kf50}Kara{\\kf50}oke".to_owned()),
                (0, 1, "{\\an1\\p1}m 0 0 l 200 0 100 100".to_owned()),
                (0, 1, "Box:{\\an3}A background box".to_owned()),
            ]);
            let mut fresh = session();
            fresh.load_script(&ordinary).unwrap();
            let expected = drawn(&mut fresh, 250);
            assert!(expected.len() > 9);

            let mut session = session();
            session
                .load_script(&script(&clipped(&format!("clip({FULL})"))))
                .unwrap();
            assert!(session.render(0).images().count() > 0);
            session.load_script(&ordinary).unwrap();
            assert!(
                drawn(&mut session, 250) == expected,
                "the pictures differ from a fresh session"
            );
        },
    );
}
