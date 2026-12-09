//! The environment that makes the built FFmpeg usable: build-time lookup, run-time library path.

use crate::ffmpeg::pins::{PINS_PATH, stamp};
use crate::ffmpeg::recipe::{INSTALL, STAMP};
use crate::system::System;
use crate::tools::HostOs;

/// The variables to set: `FFMPEG_DIR` (the absolute install folder) and the OS's run-time library path, each
/// put in front of the current value when one is set.
#[must_use]
pub fn environment(os: HostOs, sys: &dyn System) -> Vec<(String, String)> {
    let install = sys.absolute(INSTALL);
    let (name, folder, separator) = match os {
        HostOs::Linux => ("LD_LIBRARY_PATH", format!("{install}/lib"), ':'),
        HostOs::MacOs => ("DYLD_LIBRARY_PATH", format!("{install}/lib"), ':'),
        HostOs::Windows => ("PATH", format!("{install}\\bin"), ';'),
    };
    let value = match sys.env_var(name).filter(|current| !current.is_empty()) {
        Some(current) => format!("{folder}{separator}{current}"),
        None => folder,
    };
    vec![("FFMPEG_DIR".to_owned(), install), (name.to_owned(), value)]
}

/// Shell lines that set `vars`: POSIX `export` lines, or PowerShell lines on Windows.
#[must_use]
pub fn render(os: HostOs, vars: &[(String, String)]) -> String {
    vars.iter()
        .map(|(key, value)| match os {
            HostOs::Windows => format!("$env:{key} = '{}'\n", value.replace('\'', "''")),
            HostOs::Linux | HostOs::MacOs => {
                format!("export {key}='{}'\n", value.replace('\'', "'\\''"))
            }
        })
        .collect()
}

/// Checks that FFmpeg was built for the current pin file.
///
/// # Errors
/// Names the problem: the pin file is unreadable, or the stamp is missing or stale.
pub fn ready(sys: &dyn System) -> Result<(), String> {
    let pins = sys
        .read_to_string(PINS_PATH)
        .map_err(|_| format!("cannot read {PINS_PATH}"))?;
    if sys
        .read_to_string(STAMP)
        .is_ok_and(|have| have == stamp(&pins))
    {
        Ok(())
    } else {
        Err("not built for the current pins; run cargo xtask ffmpeg build".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;
    use crate::ffmpeg::recipe::STAMP;
    use crate::ffmpeg::{PINS_PATH, stamp};

    fn vars(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn environment_prepends_to_existing_values() {
        let sys = FakeSystem::default();
        assert_eq!(
            environment(HostOs::Linux, &sys),
            vars(&[
                ("FFMPEG_DIR", "/ws/.ffmpeg/install"),
                ("LD_LIBRARY_PATH", "/ws/.ffmpeg/install/lib")
            ])
        );
        let sys = FakeSystem::default().with_env("LD_LIBRARY_PATH", "/old");
        assert_eq!(
            environment(HostOs::Linux, &sys)[1].1,
            "/ws/.ffmpeg/install/lib:/old"
        );
        let sys = FakeSystem::default();
        assert_eq!(
            environment(HostOs::MacOs, &sys),
            vars(&[
                ("FFMPEG_DIR", "/ws/.ffmpeg/install"),
                ("DYLD_LIBRARY_PATH", "/ws/.ffmpeg/install/lib")
            ])
        );
        let sys = FakeSystem::default().with_env("DYLD_LIBRARY_PATH", "/old");
        assert_eq!(
            environment(HostOs::MacOs, &sys)[1].1,
            "/ws/.ffmpeg/install/lib:/old"
        );
        let sys = FakeSystem::default().with_windows_root();
        assert_eq!(
            environment(HostOs::Windows, &sys),
            vars(&[
                ("FFMPEG_DIR", r"C:\ws\.ffmpeg\install"),
                ("PATH", r"C:\ws\.ffmpeg\install\bin")
            ])
        );
        let sys = FakeSystem::default()
            .with_windows_root()
            .with_env("PATH", r"C:\old");
        assert_eq!(
            environment(HostOs::Windows, &sys)[1].1,
            r"C:\ws\.ffmpeg\install\bin;C:\old"
        );
    }

    #[test]
    fn environment_ignores_an_empty_current_value() {
        let sys = FakeSystem::default().with_env("LD_LIBRARY_PATH", "");
        assert_eq!(
            environment(HostOs::Linux, &sys)[1].1,
            "/ws/.ffmpeg/install/lib"
        );
    }

    #[test]
    fn render_quotes_for_posix_and_powershell() {
        let list = vars(&[("A", "it's"), ("B", "x")]);
        assert_eq!(
            render(HostOs::Linux, &list),
            "export A='it'\\''s'\nexport B='x'\n"
        );
        assert_eq!(render(HostOs::MacOs, &list), render(HostOs::Linux, &list));
        assert_eq!(
            render(HostOs::Windows, &list),
            "$env:A = 'it''s'\n$env:B = 'x'\n"
        );
        assert_eq!(render(HostOs::Linux, &[]), "");
    }

    #[test]
    fn ready_needs_a_matching_stamp() {
        let missing = FakeSystem::default().with_file(PINS_PATH, "pins");
        let reason = "not built for the current pins; run cargo xtask ffmpeg build";
        assert_eq!(ready(&missing), Err(reason.to_owned()));
        let stale = FakeSystem::default()
            .with_file(PINS_PATH, "pins")
            .with_file(STAMP, &stamp("old pins"));
        assert_eq!(ready(&stale), Err(reason.to_owned()));
        let current = FakeSystem::default()
            .with_file(PINS_PATH, "pins")
            .with_file(STAMP, &stamp("pins"));
        assert_eq!(ready(&current), Ok(()));
    }

    #[test]
    fn ready_needs_the_pin_file() {
        let sys = FakeSystem::default().with_file(STAMP, "x");
        assert_eq!(ready(&sys), Err("cannot read xtask/ffmpeg.toml".to_owned()));
    }
}
