//! The sample file one run of the `perf` example writes: one record per line, fields separated by tabs, times as
//! whole numbers.

/// Everything one run recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    /// The label of the adapter that drew.
    pub gpu: String,
    /// The window that was drawn.
    pub window: Window,
    /// The scenes, in the order they were played.
    pub scenes: Vec<Scene>,
    /// The resident memory of the program.
    pub memory_kib: u64,
}

/// The window of a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    /// Its width in physical pixels.
    pub width: u32,
    /// Its height in physical pixels.
    pub height: u32,
    /// Its scale factor, as written, such as `1.33`.
    pub scale: String,
}

/// What was recorded while one scene was played.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scene {
    /// Its name, such as `grid-wheel`.
    pub name: String,
    /// The frames that were drawn.
    pub frames: Vec<Frame>,
    /// When the display showed them.
    pub presents: Vec<Present>,
    /// How many of them were never shown.
    pub discarded: u64,
}

/// One frame that was drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    /// When drawing began.
    pub begin_us: u64,
    /// How long drawing took.
    pub drawing_us: u64,
    /// The processor time of the UI thread since the end of the frame before.
    pub thread_us: u64,
    /// The time of the picture hook.
    pub pictures_us: u64,
    /// Whether something still moved after this frame.
    pub moving: bool,
}

/// When the display showed a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Present {
    /// The frame, from 0 in its scene.
    pub frame: usize,
    /// When it was shown.
    pub time_ns: u64,
    /// The time of one refresh of the display; 0 when unknown.
    pub refresh_ns: u64,
}

/// Reads a sample file.
///
/// # Errors
/// Names the line that is wrong, or what is missing.
pub fn parse(text: &str) -> Result<Sample, String> {
    let mut lines = text.lines().enumerate();
    if lines.next().map(|(_, line)| line) != Some("koma-perf\t1") {
        return Err("not a sample of version 1".to_owned());
    }
    let (mut gpu, mut window, mut memory) = (None, None, None);
    let mut scenes: Vec<Scene> = Vec::new();
    let mut ended = false;
    for (index, line) in lines {
        let wrong = || format!("line {}: {line}", index + 1);
        if ended {
            return Err(wrong());
        }
        match line.split('\t').collect::<Vec<_>>().as_slice() {
            ["gpu", label] => gpu = Some((*label).to_owned()),
            ["window", width, height, scale] => {
                window = Some(Window {
                    width: width.parse().map_err(|_| wrong())?,
                    height: height.parse().map_err(|_| wrong())?,
                    scale: (*scale).to_owned(),
                });
            }
            ["scene", name] => scenes.push(Scene {
                name: (*name).to_owned(),
                ..Scene::default()
            }),
            ["memory", kib] => memory = Some(kib.parse().map_err(|_| wrong())?),
            ["end"] => ended = true,
            fields => scenes
                .last_mut()
                .and_then(|scene| record(scene, fields))
                .ok_or_else(wrong)?,
        }
    }
    if !ended {
        return Err("the sample has no end: the run was cut off".to_owned());
    }
    let missing = |part: &str| format!("the sample has no {part} line");
    Ok(Sample {
        gpu: gpu.ok_or_else(|| missing("gpu"))?,
        window: window.ok_or_else(|| missing("window"))?,
        scenes,
        memory_kib: memory.ok_or_else(|| missing("memory"))?,
    })
}

/// Adds a line that belongs to a scene; `None` when it is wrong.
fn record(scene: &mut Scene, fields: &[&str]) -> Option<()> {
    match fields {
        ["frame", begin, drawing, thread, pictures, moving] => scene.frames.push(Frame {
            begin_us: begin.parse().ok()?,
            drawing_us: drawing.parse().ok()?,
            thread_us: thread.parse().ok()?,
            pictures_us: pictures.parse().ok()?,
            moving: match *moving {
                "0" => false,
                "1" => true,
                _ => return None,
            },
        }),
        ["present", frame, time, refresh] => scene.presents.push(Present {
            frame: known(scene, frame)?,
            time_ns: time.parse().ok()?,
            refresh_ns: refresh.parse().ok()?,
        }),
        ["discard", frame] => {
            known(scene, frame)?;
            scene.discarded += 1;
        }
        _ => return None,
    }
    Some(())
}

/// The number of a frame the scene already has.
fn known(scene: &Scene, field: &str) -> Option<usize> {
    field
        .parse()
        .ok()
        .filter(|&frame| frame < scene.frames.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = concat!(
        "koma-perf\t1\n",
        "gpu\tTest GPU\n",
        "window\t1440\t900\t1.33\n",
        "scene\tgrid-wheel\n",
        "frame\t10\t2\t3\t1\t1\n",
        "frame\t16\t2\t4\t0\t0\n",
        "present\t0\t500\t6000\n",
        "discard\t1\n",
        "scene\tidle\n",
        "memory\t2048\n",
        "end\n",
    );

    const FIRST_FRAME: &str = "frame\t10\t2\t3\t1\t1";

    #[test]
    fn a_sample_is_read() {
        let grid = Scene {
            name: "grid-wheel".to_owned(),
            frames: vec![
                Frame {
                    begin_us: 10,
                    drawing_us: 2,
                    thread_us: 3,
                    pictures_us: 1,
                    moving: true,
                },
                Frame {
                    begin_us: 16,
                    drawing_us: 2,
                    thread_us: 4,
                    pictures_us: 0,
                    moving: false,
                },
            ],
            presents: vec![Present {
                frame: 0,
                time_ns: 500,
                refresh_ns: 6000,
            }],
            discarded: 1,
        };
        let idle = Scene {
            name: "idle".to_owned(),
            ..Scene::default()
        };
        assert_eq!(
            parse(GOOD),
            Ok(Sample {
                gpu: "Test GPU".to_owned(),
                window: Window {
                    width: 1440,
                    height: 900,
                    scale: "1.33".to_owned(),
                },
                scenes: vec![grid, idle],
                memory_kib: 2048,
            })
        );
    }

    #[test]
    fn a_file_without_an_end_is_refused() {
        let cut = GOOD.strip_suffix("end\n").unwrap();
        assert_eq!(
            parse(cut),
            Err("the sample has no end: the run was cut off".to_owned())
        );
    }

    #[test]
    fn a_wrong_line_is_named() {
        for wrong in [
            "frame\t10\t2\t3\t1",
            "frame\t10\t2\t3\t1\t2",
            "frame\tx\t2\t3\t1\t1",
            "frame\t10\tx\t3\t1\t1",
            "frame\t10\t2\tx\t1\t1",
            "frame\t10\t2\t3\tx\t1",
            "window\tx\t900\t1",
            "window\t1440\tx\t1",
            "memory\tx",
            "present\tx\t500\t6000",
            "discard\tx",
            "speed\t1",
        ] {
            let text = GOOD.replacen(FIRST_FRAME, wrong, 1);
            assert_eq!(parse(&text), Err(format!("line 5: {wrong}")), "{wrong}");
        }
    }

    #[test]
    fn a_wrong_time_of_a_present_is_named() {
        // After the frames, so that the frame it names is known.
        for wrong in ["present\t0\tx\t6000", "present\t0\t500\tx"] {
            let text = GOOD.replacen("present\t0\t500\t6000", wrong, 1);
            assert_eq!(parse(&text), Err(format!("line 7: {wrong}")), "{wrong}");
        }
    }

    #[test]
    fn a_record_outside_a_scene_is_a_wrong_line() {
        let text = GOOD.replacen("scene\tgrid-wheel\n", "", 1);
        assert_eq!(parse(&text), Err(format!("line 4: {FIRST_FRAME}")));
    }

    #[test]
    fn nothing_follows_the_end() {
        let text = format!("{GOOD}memory\t1\n");
        assert_eq!(parse(&text), Err("line 12: memory\t1".to_owned()));
    }

    #[test]
    fn a_sample_of_another_version_is_refused() {
        let other = GOOD.replacen("koma-perf\t1", "koma-perf\t2", 1);
        for text in [other.as_str(), ""] {
            assert_eq!(parse(text), Err("not a sample of version 1".to_owned()));
        }
    }

    #[test]
    fn missing_parts_are_named() {
        for (line, part) in [
            ("gpu\tTest GPU\n", "gpu"),
            ("window\t1440\t900\t1.33\n", "window"),
            ("memory\t2048\n", "memory"),
        ] {
            let text = GOOD.replacen(line, "", 1);
            assert_eq!(parse(&text), Err(format!("the sample has no {part} line")));
        }
    }

    #[test]
    fn a_present_of_an_unknown_frame_is_refused() {
        for (known, unknown) in [
            ("present\t0\t500\t6000", "present\t2\t500\t6000"),
            ("discard\t1", "discard\t2"),
        ] {
            let text = GOOD.replacen(known, unknown, 1);
            let error = parse(&text).unwrap_err();
            assert!(error.ends_with(unknown), "{error}");
        }
    }
}
