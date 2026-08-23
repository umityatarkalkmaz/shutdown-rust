//! A stand-in for the system `shutdown`, used only by `tests/exec.rs`.
//!
//! On Unix the fake is a shell script written at test time. Windows has no
//! equivalent: `std::process::Command::new("shutdown")` appends `.exe` and
//! only `.exe` -- it does not consult `PATHEXT` -- so a `shutdown.bat` on the
//! isolated `PATH` would never be found, and the lookup would fall through to
//! the real `C:\Windows\System32\shutdown.exe`. A fake that Windows will
//! actually run therefore has to be a genuine executable, which means a real
//! binary target rather than a file the test writes.
//!
//! It is a normal `[[bin]]`, not one behind `required-features`, on purpose: a
//! feature-gated binary makes the tests that need it compile out when the
//! feature is off, and a test suite that silently shrinks is exactly what the
//! per-platform floors in CI exist to catch. Building an extra twenty-line
//! binary is the cheaper of the two costs. It is never published -- the release
//! workflow copies one named asset -- and it can shut nothing down: it has no
//! code path that runs a command.
//!
//! Behaviour, controlled entirely by the environment:
//!
//! - `FAKE_LOG`   -- file to append the received arguments to, one per line.
//! - `FAKE_STDERR`-- text to write to stderr, if non-empty.
//! - `FAKE_EXIT`  -- exit code, default 0.

use std::io::Write;

fn main() -> std::process::ExitCode {
    let mut line = String::new();
    for arg in std::env::args().skip(1) {
        line.push_str(&arg);
        line.push('\n');
    }

    // Appending, not truncating: a test that expects one invocation and gets
    // two must be able to see the second one rather than have it overwrite the
    // first and look identical to the expected case.
    if let Some(path) = std::env::var_os("FAKE_LOG") {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .unwrap_or_else(|e| panic!("fake_shutdown could not open FAKE_LOG: {e}"));
        file.write_all(line.as_bytes())
            .expect("fake_shutdown could not write to FAKE_LOG");
    }

    if let Ok(text) = std::env::var("FAKE_STDERR")
        && !text.is_empty()
    {
        eprint!("{text}");
    }

    let code: u8 = std::env::var("FAKE_EXIT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    std::process::ExitCode::from(code)
}
