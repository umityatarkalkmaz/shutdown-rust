//! `SystemBackend` against a fake `shutdown` placed first (and only) on
//! `PATH`, using the self-relaunch technique: `SystemBackend` calls
//! `Command::new("shutdown")` internally, so the only way to control what it
//! finds is to give the *child process* an isolated `PATH`, not the test's
//! own process (`Command::env` on a `Command` the test itself spawns has no
//! effect on what `SystemBackend`, running in this same process, would find).
//!
//! On Unix the fake is a shell script written at test time; on Windows it is a
//! copy of a real binary, for the reason given below. Every test is gated per
//! platform rather than silently skipped for the whole file elsewhere, per the
//! brief.
//!
//! Scheduling and cancelling are gated tighter still, to Linux and to macOS
//! separately, because `SystemBackend` genuinely differs in *shape* between
//! them: Linux runs the command to completion and cancels with another command,
//! while macOS spawns a child that stays alive until the deadline and cancels
//! by killing it. A `#[cfg(unix)]` test cannot describe both, and one written
//! for Linux quietly asserting nothing on macOS would be worse than no test.
//!
//! Windows runs the same shape as Linux and is covered below, with one
//! exception noted next. Getting there needed the fake to be a real
//! executable: `Command::new("shutdown")` on Windows appends `.exe` and
//! consults nothing else -- not `PATHEXT` -- so a `shutdown.bat` on the
//! isolated `PATH` is simply invisible to it. The fake is therefore a copy of
//! the `fake_shutdown` binary target. The isolated `PATH` does take priority
//! over `C:\Windows\System32`: std searches the child's `PATH` first and the
//! system directory only afterwards.
//!
//! KNOWN GAP -- the absent-binary case on Windows. There is no Windows
//! equivalent of `schedule_reports_command_not_found_when_shutdown_is_absent_from_path`,
//! and there cannot be one. That search order is what rules it out: emptying
//! the child's `PATH` does not make `shutdown` unfindable, because the system
//! directory is searched next and every Windows installation has a real
//! `shutdown.exe` in it. A test written that way would not exercise the
//! not-found path at all -- it would run the machine's own shutdown command
//! with `/s /t 300` and schedule a real shutdown of the CI runner. Left
//! uncovered deliberately. `ErrorKind::CommandNotFound` is still reachable on
//! Windows in principle (a stripped system directory), just not reachable from
//! a test that is safe to run.

mod common;

#[cfg(any(unix, windows))]
use std::path::Path;
#[cfg(any(unix, windows))]
use std::process::Command;

#[cfg(any(unix, windows))]
use chrono::Utc;

#[cfg(any(unix, windows))]
use common::ISOLATE_ENV;
#[cfg(any(unix, windows))]
use shutdown_timer::backend::{CommandError, ErrorKind, Plan, ShutdownBackend, SystemBackend};
// Only the Linux cancel tests construct one: on macOS an `Armed` comes back
// from `schedule` holding the real child, and fabricating one would be
// describing a state the platform never produces.
#[cfg(any(target_os = "linux", windows))]
use shutdown_timer::backend::Armed;

#[cfg(any(unix, windows))]
fn make_plan(argv: &[&str]) -> Plan {
    let now = Utc::now().fixed_offset();
    Plan {
        argv: argv.iter().map(|s| s.to_string()).collect(),
        requested_at: now,
        effective_at: now,
    }
}

/// Runs `child_dir`'s isolated re-launch of `current_exe --exact test_name`
/// with the given extra environment variables (`PATH` is always exactly
/// `child_dir`, never `child_dir` prepended to the real `PATH`), and returns
/// the child's output. Panics with the child's stderr if it did not exit 0,
/// so a failed in-child assertion is visible in the parent's test output.
#[cfg(any(unix, windows))]
fn run_isolated(
    test_name: &str,
    child_dir: &Path,
    extra_env: &[(&str, &str)],
) -> std::process::Output {
    let mut cmd = Command::new(std::env::current_exe().expect("current_exe"));
    cmd.args(["--exact", test_name])
        .env("PATH", child_dir) // ONLY the fake dir -- never prepended to the real PATH.
        .env(ISOLATE_ENV, "1");
    for (key, value) in extra_env {
        cmd.env(key, value);
    }
    let output = cmd.output().expect("spawn isolated child");
    assert!(
        output.status.success(),
        "isolated child for {test_name} failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[cfg(target_os = "linux")]
#[test]
fn schedule_runs_the_planned_argv_and_reports_success() {
    if std::env::var_os(ISOLATE_ENV).is_some() {
        let plan = make_plan(&["shutdown", "-h", "+5"]);
        let mut backend = SystemBackend;
        let result = backend.schedule(&plan);
        assert!(
            result.is_ok(),
            "expected a successful schedule, got {result:?}"
        );
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    common::write_fake_shutdown(dir.path());
    let log = dir.path().join("log");

    run_isolated(
        "schedule_runs_the_planned_argv_and_reports_success",
        dir.path(),
        &[("FAKE_LOG", log.to_str().unwrap()), ("FAKE_EXIT", "0")],
    );

    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "-h\n+5\n",
        "the fake shutdown must have received exactly the planned argv tail"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn schedule_reports_command_failed_for_a_nonzero_exit() {
    if std::env::var_os(ISOLATE_ENV).is_some() {
        let plan = make_plan(&["shutdown", "-h", "+5"]);
        let mut backend = SystemBackend;
        match backend.schedule(&plan) {
            Err(CommandError {
                kind: ErrorKind::CommandFailed,
                status: Some(7),
                stderr,
                ..
            }) => {
                assert!(
                    stderr.contains("Device or resource busy"),
                    "expected the real stderr text to be carried, got {stderr:?}"
                );
            }
            other => panic!("expected CommandFailed with status 7, got {other:?}"),
        }
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    common::write_fake_shutdown(dir.path());
    let log = dir.path().join("log");

    run_isolated(
        "schedule_reports_command_failed_for_a_nonzero_exit",
        dir.path(),
        &[
            ("FAKE_LOG", log.to_str().unwrap()),
            ("FAKE_EXIT", "7"),
            ("FAKE_STDERR", "Device or resource busy"),
        ],
    );

    assert_eq!(std::fs::read_to_string(&log).unwrap(), "-h\n+5\n");
}

#[cfg(unix)]
#[test]
fn schedule_reports_command_not_found_when_shutdown_is_absent_from_path() {
    if std::env::var_os(ISOLATE_ENV).is_some() {
        let plan = make_plan(&["shutdown", "-h", "+5"]);
        let mut backend = SystemBackend;
        match backend.schedule(&plan) {
            Err(CommandError {
                kind: ErrorKind::CommandNotFound,
                ..
            }) => {}
            other => panic!("expected CommandNotFound, got {other:?}"),
        }
        return;
    }

    // An isolated, genuinely empty directory: no fake binary is written into
    // it at all, so `Command::new("shutdown")` cannot find anything --
    // neither the fake nor (because PATH holds only this directory) the
    // real system `shutdown`.
    let dir = tempfile::tempdir().unwrap();

    run_isolated(
        "schedule_reports_command_not_found_when_shutdown_is_absent_from_path",
        dir.path(),
        &[],
    );
}

#[cfg(target_os = "linux")]
#[test]
fn cancel_runs_the_plan_cancel_argv_and_reports_success() {
    if std::env::var_os(ISOLATE_ENV).is_some() {
        let mut backend = SystemBackend;
        let result = backend.cancel(Armed::os_held());
        assert!(
            result.is_ok(),
            "expected a successful cancel, got {result:?}"
        );
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    common::write_fake_shutdown(dir.path());
    let log = dir.path().join("log");

    run_isolated(
        "cancel_runs_the_plan_cancel_argv_and_reports_success",
        dir.path(),
        &[("FAKE_LOG", log.to_str().unwrap()), ("FAKE_EXIT", "0")],
    );

    // Linux's plan_cancel() argv tail, per SPEC.md section 7 / golden.rs.
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "-c\n");
}

#[cfg(target_os = "linux")]
#[test]
fn cancel_reports_command_failed_for_a_nonzero_exit() {
    if std::env::var_os(ISOLATE_ENV).is_some() {
        let mut backend = SystemBackend;
        match backend.cancel(Armed::os_held()) {
            Err(CommandError {
                kind: ErrorKind::CommandFailed,
                status: Some(1),
                stderr,
                ..
            }) => {
                assert!(stderr.contains("nothing scheduled"));
            }
            other => panic!("expected CommandFailed with status 1, got {other:?}"),
        }
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    common::write_fake_shutdown(dir.path());
    let log = dir.path().join("log");

    run_isolated(
        "cancel_reports_command_failed_for_a_nonzero_exit",
        dir.path(),
        &[
            ("FAKE_LOG", log.to_str().unwrap()),
            ("FAKE_EXIT", "1"),
            ("FAKE_STDERR", "nothing scheduled"),
        ],
    );

    assert_eq!(std::fs::read_to_string(&log).unwrap(), "-c\n");
}

#[cfg(unix)]
#[test]
fn immediate_runs_the_plan_immediate_argv_and_reports_success() {
    if std::env::var_os(ISOLATE_ENV).is_some() {
        let mut backend = SystemBackend;
        let result = backend.immediate();
        assert!(
            result.is_ok(),
            "expected a successful immediate shutdown, got {result:?}"
        );
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    common::write_fake_shutdown(dir.path());
    let log = dir.path().join("log");

    run_isolated(
        "immediate_runs_the_plan_immediate_argv_and_reports_success",
        dir.path(),
        &[("FAKE_LOG", log.to_str().unwrap()), ("FAKE_EXIT", "0")],
    );

    // Linux's plan_immediate() argv tail, per SPEC.md section 7 / golden.rs.
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "-h\nnow\n");
}

#[cfg(unix)]
#[test]
fn immediate_reports_command_failed_for_a_nonzero_exit() {
    if std::env::var_os(ISOLATE_ENV).is_some() {
        let mut backend = SystemBackend;
        match backend.immediate() {
            Err(CommandError {
                kind: ErrorKind::CommandFailed,
                status: Some(1),
                stderr,
                ..
            }) => {
                assert!(stderr.contains("Device or resource busy"));
            }
            other => panic!("expected CommandFailed with status 1, got {other:?}"),
        }
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    common::write_fake_shutdown(dir.path());
    let log = dir.path().join("log");

    run_isolated(
        "immediate_reports_command_failed_for_a_nonzero_exit",
        dir.path(),
        &[
            ("FAKE_LOG", log.to_str().unwrap()),
            ("FAKE_EXIT", "1"),
            ("FAKE_STDERR", "Device or resource busy"),
        ],
    );

    assert_eq!(std::fs::read_to_string(&log).unwrap(), "-h\nnow\n");
}

// --- The second immediate-shutdown route (macOS's AppleScript fallback) ---
//
// `SystemBackend::platform()` returns `Platform::HOST`, fixed at compile time
// to the target this binary was built for (see `Platform::HOST`'s doc
// comment: deliberately no runtime override, so there is no path left to
// silently pick the wrong platform). On this Linux build that is always
// `Platform::Linux`, for which `plan_immediate_fallback` returns `None` --
// so the two tests that actually drive `SystemBackend` through the
// osascript retry are `#[cfg(target_os = "macos")]` and cannot be exercised
// (compiled or run) from this container. They are verified to type-check
// against the real `x86_64-apple-darwin` std via
// `cargo check --target x86_64-apple-darwin --tests`, but "red" for them can
// only be confirmed on macOS. See the accompanying report for detail.

/// Portable safety net, not gated to macOS: a correct implementation must
/// never spawn the second route once the first command already succeeded,
/// on *any* platform. On Windows and Linux this holds trivially because
/// `plan_immediate_fallback` returns `None` there regardless of success or
/// failure (already covered by the pure tests in `state_machine.rs`); on
/// macOS it is not trivial at all, since that is exactly the platform where
/// a spurious `osascript` call would otherwise go unnoticed. Written to run
/// everywhere so the same assertion also protects macOS once this suite runs
/// there.
#[cfg(unix)]
#[test]
fn immediate_never_spawns_a_second_route_when_the_first_succeeds() {
    if std::env::var_os(ISOLATE_ENV).is_some() {
        let mut backend = SystemBackend;
        let result = backend.immediate();
        assert!(
            result.is_ok(),
            "expected a successful immediate shutdown, got {result:?}"
        );
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    common::write_fake_shutdown(dir.path());
    common::write_fake_executable(dir.path(), "osascript", "FAKE_OSASCRIPT");
    let shutdown_log = dir.path().join("log");
    let osascript_log = dir.path().join("osascript_log");

    run_isolated(
        "immediate_never_spawns_a_second_route_when_the_first_succeeds",
        dir.path(),
        &[
            ("FAKE_LOG", shutdown_log.to_str().unwrap()),
            ("FAKE_EXIT", "0"),
            ("FAKE_OSASCRIPT_LOG", osascript_log.to_str().unwrap()),
            ("FAKE_OSASCRIPT_EXIT", "0"),
        ],
    );

    assert_eq!(std::fs::read_to_string(&shutdown_log).unwrap(), "-h\nnow\n");
    assert!(
        !osascript_log.exists(),
        "osascript must never run when the first command already succeeded, but its log exists"
    );
}

/// API.md `ShutdownBackend::immediate`: "Where `plan_immediate_fallback`
/// offers a second route, it is tried after the first fails." macOS-only:
/// this is the platform where a second route exists at all.
#[cfg(target_os = "macos")]
#[test]
fn immediate_tries_the_second_route_after_the_first_fails_and_reports_success() {
    if std::env::var_os(ISOLATE_ENV).is_some() {
        let mut backend = SystemBackend;
        let result = backend.immediate();
        assert!(
            result.is_ok(),
            "the AppleScript route succeeded and must make immediate() report success, got {result:?}"
        );
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    common::write_fake_shutdown(dir.path());
    common::write_fake_executable(dir.path(), "osascript", "FAKE_OSASCRIPT");
    let shutdown_log = dir.path().join("log");
    let osascript_log = dir.path().join("osascript_log");

    run_isolated(
        "immediate_tries_the_second_route_after_the_first_fails_and_reports_success",
        dir.path(),
        &[
            ("FAKE_LOG", shutdown_log.to_str().unwrap()),
            ("FAKE_EXIT", "1"),
            ("FAKE_STDERR", "not privileged"),
            ("FAKE_OSASCRIPT_LOG", osascript_log.to_str().unwrap()),
            ("FAKE_OSASCRIPT_EXIT", "0"),
        ],
    );

    assert_eq!(std::fs::read_to_string(&shutdown_log).unwrap(), "-h\nnow\n");
    assert_eq!(
        std::fs::read_to_string(&osascript_log).unwrap(),
        "-e\ntell application \"System Events\" to shut down\n"
    );
}

/// API.md `ShutdownBackend::immediate`: "The error reported is the *first*
/// command's ... A failure of the second route is reported too, never
/// swallowed, but it does not replace the first." A test that would pass
/// whichever argv ended up in the error is not testing this: the assertion
/// below fails if the reported argv is osascript's instead of shutdown's.
#[cfg(target_os = "macos")]
#[test]
fn immediate_reports_the_first_commands_error_when_both_routes_fail() {
    if std::env::var_os(ISOLATE_ENV).is_some() {
        let mut backend = SystemBackend;
        match backend.immediate() {
            Err(CommandError { argv, stderr, .. }) => {
                assert_eq!(
                    argv,
                    vec!["shutdown".to_string(), "-h".to_string(), "now".to_string()],
                    "the reported error must carry the FIRST command's argv (shutdown), not osascript's"
                );
                assert!(
                    stderr.contains("not privileged"),
                    "the reported error must carry the first command's stderr, got {stderr:?}"
                );
            }
            other => panic!("expected an Err carrying shutdown's failure, got {other:?}"),
        }
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    common::write_fake_shutdown(dir.path());
    common::write_fake_executable(dir.path(), "osascript", "FAKE_OSASCRIPT");
    let shutdown_log = dir.path().join("log");
    let osascript_log = dir.path().join("osascript_log");

    run_isolated(
        "immediate_reports_the_first_commands_error_when_both_routes_fail",
        dir.path(),
        &[
            ("FAKE_LOG", shutdown_log.to_str().unwrap()),
            ("FAKE_EXIT", "1"),
            ("FAKE_STDERR", "not privileged"),
            ("FAKE_OSASCRIPT_LOG", osascript_log.to_str().unwrap()),
            ("FAKE_OSASCRIPT_EXIT", "1"),
            ("FAKE_OSASCRIPT_STDERR", "AppleScript could not shut down"),
        ],
    );

    // Both must have actually run -- otherwise "the error carries the first
    // command's argv" would be true vacuously, because the second was never
    // attempted at all.
    assert_eq!(std::fs::read_to_string(&shutdown_log).unwrap(), "-h\nnow\n");
    assert_eq!(
        std::fs::read_to_string(&osascript_log).unwrap(),
        "-e\ntell application \"System Events\" to shut down\n"
    );
}

/// macOS keeps the scheduled shutdown as a live child process -- SPEC.md
/// section 7, "Long-lived process". This is the half of scheduling that the
/// Linux tests above cannot describe: nothing is run to completion, and the
/// evidence of success is a process that is still there afterwards.
#[cfg(target_os = "macos")]
#[test]
fn schedule_keeps_the_spawned_child_alive_on_macos() {
    if std::env::var_os(ISOLATE_ENV).is_some() {
        let plan = make_plan(&["shutdown", "-h", "23:59"]);
        let mut backend = SystemBackend;
        let armed = backend
            .schedule(&plan)
            .expect("spawning the fake must succeed");
        let pid = armed
            .pid()
            .expect("macOS holds the pending shutdown as a child, so a pid must exist");

        // Still running: `kill -0` succeeds only for a live process. If
        // `schedule` had waited for the command, this fake would have slept
        // out its full life before returning and the test would never reach
        // here at all.
        //
        // Absolute path, because `PATH` in this child holds nothing but the
        // directory containing the fake `shutdown` -- that isolation is what
        // makes the absent-binary case honest, and it applies to the test's own
        // tools just as much as to the code under test.
        let alive = Command::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .status()
            .expect("run /bin/kill -0");
        assert!(
            alive.success(),
            "the spawned shutdown child ({pid}) is not running"
        );

        // Cancelling it must actually end it.
        backend.cancel(armed).expect("cancelling kills the child");
        let still_alive = Command::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .status()
            .expect("run /bin/kill -0");
        assert!(
            !still_alive.success(),
            "the child ({pid}) survived cancellation, so the shutdown is still pending"
        );
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    write_sleeping_fake_shutdown(dir.path());
    run_isolated(
        "schedule_keeps_the_spawned_child_alive_on_macos",
        dir.path(),
        &[("FAKE_LOG", "/dev/null")],
    );
}

/// A fake `shutdown` that stays alive the way BSD's does, rather than exiting
/// immediately. Local to this test: every other fake here is expected to
/// return, and one that sleeps would hang them.
#[cfg(target_os = "macos")]
fn write_sleeping_fake_shutdown(dir: &Path) {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    let path = dir.join("shutdown");
    let mut file = std::fs::File::create(&path).expect("create sleeping fake shutdown");
    writeln!(file, "#!/bin/sh").unwrap();
    writeln!(file, "printf '%s\\n' \"$@\" >> \"$FAKE_LOG\"").unwrap();
    // Absolute path for the same reason the test calls `/bin/kill`: this
    // script runs with the isolated `PATH`, which contains only the directory
    // it lives in. Long enough that the test finishes first, short enough that
    // a leaked child cannot outlive the CI job.
    writeln!(file, "/bin/sleep 60").unwrap();
    file.flush().unwrap();
    drop(file);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .expect("chmod sleeping fake shutdown");
}

// ---------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------
//
// Same shape as Linux -- `schedule` and `cancel` both run a command to
// completion -- so these mirror the Linux tests above with the Windows argv.
//
// The fake is a copy of the `fake_shutdown` binary rather than a script.
// `Command::new("shutdown")` appends `.exe` and consults nothing else, so a
// `.bat` on the isolated `PATH` is invisible to it; see the module docs on
// `src/bin/fake_shutdown.rs`.

/// Copies the `fake_shutdown` binary into `dir` under the name the plan asks
/// for, so the isolated `PATH` resolves `shutdown` to it.
#[cfg(windows)]
fn install_fake_shutdown(dir: &std::path::Path) {
    std::fs::copy(
        env!("CARGO_BIN_EXE_fake_shutdown"),
        dir.join("shutdown.exe"),
    )
    .expect("copy fake_shutdown into the isolated PATH directory");
}

#[cfg(windows)]
#[test]
fn schedule_runs_the_planned_argv_and_reports_success_on_windows() {
    if std::env::var_os(ISOLATE_ENV).is_some() {
        let plan = make_plan(&["shutdown", "/s", "/t", "300"]);
        let mut backend = SystemBackend;
        let result = backend.schedule(&plan);
        assert!(
            result.is_ok(),
            "expected a successful schedule, got {result:?}"
        );
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    install_fake_shutdown(dir.path());
    let log = dir.path().join("log");

    run_isolated(
        "schedule_runs_the_planned_argv_and_reports_success_on_windows",
        dir.path(),
        &[("FAKE_LOG", log.to_str().unwrap()), ("FAKE_EXIT", "0")],
    );

    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "/s\n/t\n300\n",
        "the fake shutdown must have received exactly the planned argv tail"
    );
}

#[cfg(windows)]
#[test]
fn schedule_reports_command_failed_for_a_nonzero_exit_on_windows() {
    if std::env::var_os(ISOLATE_ENV).is_some() {
        let plan = make_plan(&["shutdown", "/s", "/t", "300"]);
        let mut backend = SystemBackend;
        match backend.schedule(&plan) {
            Ok(_) => panic!("a nonzero exit must not be reported as success"),
            Err(CommandError {
                kind,
                status,
                stderr,
                ..
            }) => {
                assert_eq!(kind, ErrorKind::CommandFailed);
                assert_eq!(status, Some(1));
                assert!(
                    stderr.contains("Access is denied"),
                    "stderr must be carried through, got {stderr:?}"
                );
            }
        }
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    install_fake_shutdown(dir.path());
    let log = dir.path().join("log");

    run_isolated(
        "schedule_reports_command_failed_for_a_nonzero_exit_on_windows",
        dir.path(),
        &[
            ("FAKE_LOG", log.to_str().unwrap()),
            ("FAKE_EXIT", "1"),
            ("FAKE_STDERR", "Access is denied.(5)"),
        ],
    );
}

#[cfg(windows)]
#[test]
fn cancel_runs_the_plan_cancel_argv_and_reports_success_on_windows() {
    if std::env::var_os(ISOLATE_ENV).is_some() {
        let mut backend = SystemBackend;
        let result = backend.cancel(Armed::os_held());
        assert!(
            result.is_ok(),
            "expected a successful cancel, got {result:?}"
        );
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    install_fake_shutdown(dir.path());
    let log = dir.path().join("log");

    run_isolated(
        "cancel_runs_the_plan_cancel_argv_and_reports_success_on_windows",
        dir.path(),
        &[("FAKE_LOG", log.to_str().unwrap()), ("FAKE_EXIT", "0")],
    );

    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "/a\n",
        "cancelling on Windows must run `shutdown /a`"
    );
}

#[cfg(windows)]
#[test]
fn cancel_reports_command_failed_for_a_nonzero_exit_on_windows() {
    if std::env::var_os(ISOLATE_ENV).is_some() {
        let mut backend = SystemBackend;
        match backend.cancel(Armed::os_held()) {
            Ok(()) => panic!(
                "a failed cancellation reported as success is the defect this port exists to fix"
            ),
            Err(CommandError { kind, status, .. }) => {
                assert_eq!(kind, ErrorKind::CommandFailed);
                assert_eq!(status, Some(1));
            }
        }
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    install_fake_shutdown(dir.path());
    let log = dir.path().join("log");

    run_isolated(
        "cancel_reports_command_failed_for_a_nonzero_exit_on_windows",
        dir.path(),
        &[("FAKE_LOG", log.to_str().unwrap()), ("FAKE_EXIT", "1")],
    );
}

#[cfg(windows)]
#[test]
fn immediate_runs_the_plan_immediate_argv_and_reports_success_on_windows() {
    if std::env::var_os(ISOLATE_ENV).is_some() {
        let mut backend = SystemBackend;
        let result = backend.immediate();
        assert!(
            result.is_ok(),
            "expected a successful immediate shutdown, got {result:?}"
        );
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    install_fake_shutdown(dir.path());
    let log = dir.path().join("log");

    run_isolated(
        "immediate_runs_the_plan_immediate_argv_and_reports_success_on_windows",
        dir.path(),
        &[("FAKE_LOG", log.to_str().unwrap()), ("FAKE_EXIT", "0")],
    );

    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "/s\n/t\n0\n",
        "an immediate shutdown on Windows must run `shutdown /s /t 0`"
    );
}

#[cfg(windows)]
#[test]
fn immediate_has_no_second_route_on_windows_and_reports_the_failure() {
    if std::env::var_os(ISOLATE_ENV).is_some() {
        let mut backend = SystemBackend;
        match backend.immediate() {
            Ok(()) => panic!("a failed immediate shutdown must not be reported as success"),
            Err(CommandError { kind, status, .. }) => {
                assert_eq!(kind, ErrorKind::CommandFailed);
                assert_eq!(status, Some(1));
            }
        }
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    install_fake_shutdown(dir.path());
    let log = dir.path().join("log");

    run_isolated(
        "immediate_has_no_second_route_on_windows_and_reports_the_failure",
        dir.path(),
        &[("FAKE_LOG", log.to_str().unwrap()), ("FAKE_EXIT", "1")],
    );

    // `plan_immediate_fallback` has no Windows route, so exactly one command
    // must have run. A second line here would mean the fallback fired on a
    // platform that has none.
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "/s\n/t\n0\n",
        "Windows has no second immediate-shutdown route, so only one command may run"
    );
}
