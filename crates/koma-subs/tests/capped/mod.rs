//! Runs a memory test in a child process whose address space is limited. These tests ask libass for far more
//! than it may take, so a library without Koma's patch (`FFMPEG_DIR` unset, or built from older pins) must
//! fail them rather than use up the machine's memory.

use std::process::Command;

/// Set in the child, which runs the test itself.
const CHILD: &str = "KOMA_SUBS_CAPPED_TEST";

/// Far more than any of these tests needs with the patched library.
const ADDRESS_SPACE: u64 = 3 * 1024 * 1024 * 1024;

/// Runs `body`, the whole of the test `name`. On Linux it runs in a process of its own, under the limit.
pub fn capped(name: &str, body: impl FnOnce()) {
    if !cfg!(target_os = "linux") || std::env::var_os(CHILD).is_some() {
        body();
        return;
    }
    let output = Command::new("prlimit")
        .arg(format!("--as={ADDRESS_SPACE}"))
        .arg("--")
        .arg(std::env::current_exe().unwrap())
        .args([name, "--exact", "--nocapture"])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let report = String::from_utf8_lossy(&output.stdout);
    // A name that matches no test would pass without running anything.
    assert!(
        output.status.success() && report.contains("test result: ok. 1 passed"),
        "{name} failed under the address space limit:\n{report}{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
