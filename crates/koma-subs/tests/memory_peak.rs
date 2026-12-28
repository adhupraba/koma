//! The bundled libass keeps its memory bounded over frames and within one (ADR-0068), seen in a process's
//! peak resident memory. Each test runs in a process of its own, so nothing else adds to its number.

#![allow(clippy::unwrap_used)] // test code: a failed unwrap is a failed test
#![cfg(target_os = "linux")]

mod capped;

use std::fmt::Write as _;
use std::sync::{Mutex, MutexGuard, PoisonError};

use capped::capped;
use koma_subs::{Margins, RendererConfig, Session, fonts::BUNDLED_FONTS};

/// These tests use a lot of memory, so they take turns.
fn serial() -> MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Fails when this process has ever held more than `mib` MiB.
fn assert_peak_below(mib: u64) {
    let peak = peak_kib();
    assert!(peak < mib * 1024, "peak {peak} KiB, limit {mib} MiB");
}

fn peak_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))
        .and_then(|value| value.split_whitespace().next())
        .and_then(|value| value.parse().ok())
        .unwrap()
}

fn session() -> Session {
    let config = RendererConfig {
        width: 1920,
        height: 1080,
        storage_width: 1920,
        storage_height: 1080,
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

/// A script of events given as `(start, end, text)` with times in ASS form.
fn script(events: &[(String, String, String)]) -> String {
    let mut script = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n\
        [V4+ Styles]\n\
        Format: Name, Fontname, Fontsize, PrimaryColour, Outline, Shadow\n\
        Style: Default,Instrument Sans,20,&H00FFFFFF,2,1\n\n\
        [Events]\n\
        Format: Start, End, Style, Text\n"
        .to_owned();
    for (start, end, text) in events {
        writeln!(script, "Dialogue: {start},{end},Default,{text}").unwrap();
    }
    script
}

fn time(ms: u32) -> String {
    format!("0:00:{:02}.{:02}", ms / 1000, ms % 1000 / 10)
}

#[test]
fn piled_glyphs_do_not_pile_up_over_frames() {
    let _turn = serial();
    capped("piled_glyphs_do_not_pile_up_over_frames", || {
        // Glyphs on top of each other: each combined bitmap is small and keeps many glyph bitmaps alive.
        let pile = format!(
            "{{\\an5\\pos(960,540)\\fnKoma Test\\fs400\\bord0\\shad0\\fsp-319.7\\t(0,10000,\\frz90)}}{}",
            "A".repeat(64)
        );
        let mut session = session();
        session
            .load_script(&script(&[(time(0), time(10_000), pile)]))
            .unwrap();
        for frame in 0..250 {
            assert!(session.render(frame * 40).images().count() > 0);
        }
        assert_peak_below(700);
    });
}

#[test]
fn ever_new_font_names_are_let_go() {
    let _turn = serial();
    capped("ever_new_font_names_are_let_go", || {
        // A hundred new names in each of 200 frames.
        let names = |from: u32, count: u32| {
            (from..from + count).fold(String::new(), |mut text, name| {
                write!(text, "{{\\fnName {name}}}a").unwrap();
                text
            })
        };
        let mut events: Vec<_> = (0..200)
            .map(|frame| {
                let start = frame * 40;
                (time(start), time(start + 40), names(frame * 100, 100))
            })
            .collect();
        // Then 20000 names in one frame, and ordinary text after it.
        events.push((time(9000), time(9040), names(20_000, 20_000)));
        events.push((time(9040), time(9080), "Ordinary text".to_owned()));
        let mut session = session();
        session.load_script(&script(&events)).unwrap();
        for frame in 0..200 {
            assert!(
                session.render(frame * 40).images().count() > 0,
                "frame {frame}"
            );
        }
        let _ = session.render(9000);
        assert!(session.render(9040).images().count() > 0);
        assert_peak_below(700);
    });
}

#[test]
fn the_outlines_of_one_frame_count_against_its_budget() {
    let _turn = serial();
    capped("the_outlines_of_one_frame_count_against_its_budget", || {
        // 250000 borders of one glyph, each another outline.
        let borders: Vec<_> = (0..500_u32)
            .map(|x| {
                let text = (0..500_u32).fold(
                    format!(
                        "{{\\q2\\an7\\pos(0,0)\\shad0\\fs1000\\xbord{}}}",
                        1.0 + f64::from(x) / 4.0
                    ),
                    |mut text, y| {
                        write!(text, "{{\\ybord{}}}@", 1.0 + f64::from(y) / 4.0).unwrap();
                        text
                    },
                );
                (time(0), time(40), text)
            })
            .collect();
        let mut session = session();
        session.load_script(&script(&borders)).unwrap();
        let _ = session.render(0);
        assert_peak_below(750);
    });
}

#[test]
fn the_outlines_kept_between_frames_are_bounded_in_bytes() {
    let _turn = serial();
    capped(
        "the_outlines_kept_between_frames_are_bounded_in_bytes",
        || {
            // A large drawing whose border grows, so that every frame strokes it anew.
            let points = (0..30_000_u32).fold(String::new(), |mut points, i| {
                write!(points, " {} {}", 100 + i / 150, 300 + 40 * (i % 2)).unwrap();
                points
            });
            let text = format!(
                "{{\\an7\\pos(0,0)\\shad0\\bord1\\t(0,60000,\\bord30)\\p1}}m 0 0 l{points}"
            );
            let mut session = session();
            session
                .load_script(&script(&[(time(0), time(59_000), text)]))
                .unwrap();
            for frame in 0..400 {
                assert!(session.render(frame * 100).images().count() > 0);
            }
            assert_peak_below(500);
        },
    );
}

#[test]
fn the_keys_of_combined_bitmaps_hold_no_spare_room() {
    let _turn = serial();
    capped("the_keys_of_combined_bitmaps_hold_no_spare_room", || {
        // Another shadow for every glyph gives every glyph a combined bitmap of its own.
        let events: Vec<_> = (0..10_u32)
            .map(|event| {
                let text = (0..60_000_u32).fold(
                    "{\\an7\\pos(0,0)\\fs1\\bord0}".to_owned(),
                    |mut text, i| {
                        let shadow = 1.0 + f64::from(event * 60_000 + i) * 0.02;
                        write!(text, "{{\\shad{shadow:.2}}}a").unwrap();
                        text
                    },
                );
                (time(0), time(40), text)
            })
            .collect();
        let mut session = session();
        session.load_script(&script(&events)).unwrap();
        assert!(session.render(0).images().count() > 0);
        assert_peak_below(800);
    });
}

#[test]
fn a_single_stroked_drawing_is_bounded() {
    let _turn = serial();
    capped("a_single_stroked_drawing_is_bounded", || {
        // Many sharp corners stroked with a thick border stress outline growth;
        // repeated cubic curves stress the rasterizer segment buffers.
        let segments = (0..50_000_u32).fold(String::new(), |mut out, i| {
            let x = 20 + (i % 400) * 4;
            let y = 20 + (i / 400) * 6 + if i % 2 == 0 { 0 } else { 4 };
            write!(out, " {x} {y}").unwrap();
            out
        });
        let stroked = format!("{{\\an7\\pos(0,0)\\shad0\\bord50\\p1}}m 20 20 l{segments}");
        let curves = (0..5_000_u32).fold(String::new(), |mut out, i| {
            let x = f64::from(i % 200) * 8.0;
            let y = f64::from(i / 200) * 30.0;
            write!(
                out,
                " b {} {} {} {} {} {}",
                x + 200.0,
                y - 180.0,
                x - 200.0,
                y + 180.0,
                x + 8.0,
                y
            )
            .unwrap();
            out
        });
        let cubic_drawing = format!("{{\\an7\\pos(0,0)\\shad0\\bord1\\p1}}m 0 0{curves}");
        let mut session = session();
        session
            .load_script(&script(&[
                (time(0), time(40), stroked),
                (time(40), time(80), cubic_drawing),
            ]))
            .unwrap();
        let _ = session.render(0);
        let _ = session.render(40);
        assert_peak_below(750);
    });
}
