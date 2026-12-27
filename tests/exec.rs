//! `SystemBackend` against a fake `shutdown` placed first (and only) on
//! `PATH`, using the self-relaunch technique: `SystemBackend` calls
//! `Command::new("shutdown")` internally, so the only way to control what it
//! finds is to give the *child process* an isolated `PATH`, not the test's
//! own process (`Command::env` on a `Command` the test itself spawns has no
//! effect on what `SystemBackend`, running in this same process, would find).
//!
//! Unix-only: the fake binary is a shell script. Gated per test rather than
//! silently skipped for the whole file elsewhere, per the brief.
//!
//! Scheduling and cancelling are gated tighter still, to Linux and to macOS
//! separately, because `SystemBackend` genuinely differs in *shape* between
//! them: Linux runs the command to completion and cancels with another command,
//! while macOS spawns a child that stays alive until the deadline and cancels
//! by killing it. A `#[cfg(unix)]` test cannot describe both, and one written
//! for Linux quietly asserting nothing on macOS would be worse than no test.
//!
//! KNOWN GAP -- Windows. Nothing in this file runs on Windows, so
//! `SystemBackend`'s execution path is unverified on the platform this
//! application is most likely to be used on. The technique does not port,
//! and the reason is in how std resolves a program name there.
//!
//! `sys::process::windows` searches, in order: (1) the *child's* `PATH`, (2)
//! the directory of the running executable, (3) the system directory, (4) the
//! Windows directory, (5) the parent process's `PATH`. Order 1 looks like it
//! would do exactly what this file needs -- but it is consulted only when the
//! `Command` has had `PATH` set on it explicitly, and `build_command` sets no
//! environment at all. So order 1 is skipped, the search reaches the system
//! directory at order 3, and finds the real `C:\Windows\System32\shutdown.exe`
//! sitting there. The process-level `PATH` the self-relaunch installs is order
//! 5 and is never reached.
//!
//! That defeats both halves at once. A fake on the isolated `PATH` is never
//! found, so the present-binary tests would run the machine's own shutdown
//! command; and emptying the `PATH` does not make `shutdown` unfindable, so
//! there is no absent-binary case either. This was tried, on real CI: the
//! Windows job stopped responding partway through the suite and never uploaded
//! a log, which is what a runner shutting itself down looks like. Reverted in
//! ee3d379.
//!
//! Closing this needs a seam -- a way to point `SystemBackend` at a specific
//! program rather than at whatever the name resolves to -- which is a design
//! change to the backend, not something a test can arrange from outside.
//! Left open deliberately.

mod common;

#[cfg(unix)]
use std::path::Path;
#[cfg(unix)]
use std::process::Command;

#[cfg(unix)]
use chrono::Utc;

#[cfg(unix)]
use common::ISOLATE_ENV;
#[cfg(unix)]
use shutdown_timer::backend::{CommandError, ErrorKind, Plan, ShutdownBackend, SystemBackend};
// Only the Linux cancel tests construct one: on macOS an `Armed` comes back
// from `schedule` holding the real child, and fabricating one would be
// describing a state the platform never produces.
#[cfg(target_os = "linux")]
use shutdown_timer::backend::Armed;

#[cfg(unix)]
fn make_plan(argv: &[&str]) -> Plan {
    let now = Utc::now().fixed_offset();
    Plan {
        argv: argv.iter().map(std::string::ToString::to_string).collect(),
        requested_at: now,
        effective_at: now,
    }
}

/// Runs `child_dir`'s isolated re-launch of `current_exe --exact test_name`
/// with the given extra environment variables (`PATH` is always exactly
/// `child_dir`, never `child_dir` prepended to the real `PATH`), and returns
/// the child's output. Panics with the child's stderr if it did not exit 0,
/// so a failed in-child assertion is visible in the parent's test output.
#[cfg(unix)]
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

/// Without root, `shutdown` on macOS exits at once with "NOT super-user".
/// Spawning it still succeeds, so this used to be reported as a scheduled
/// shutdown that then never came.
#[cfg(target_os = "macos")]
#[test]
fn schedule_reports_a_refusal_that_ends_the_child_at_once_on_macos() {
    if std::env::var_os(ISOLATE_ENV).is_some() {
        let mut backend = SystemBackend;
        match backend.schedule(&make_plan(&["shutdown", "-h", "23:59"])) {
            Err(CommandError {
                kind: ErrorKind::NotPermitted,
                status: Some(1),
                stderr,
                ..
            }) => assert!(stderr.contains("NOT super-user"), "{stderr:?}"),
            other => panic!("expected NotPermitted with status 1, got {other:?}"),
        }
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    common::write_fake_shutdown(dir.path());
    run_isolated(
        "schedule_reports_a_refusal_that_ends_the_child_at_once_on_macos",
        dir.path(),
        &[
            ("FAKE_LOG", "/dev/null"),
            ("FAKE_EXIT", "1"),
            ("FAKE_STDERR", "shutdown: NOT super-user"),
        ],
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
    writeln!(file, "#!/bin/sh").expect("write sleeping fake shutdown");
    writeln!(file, "printf '%s\\n' \"$@\" >> \"$FAKE_LOG\"").expect("write sleeping fake shutdown");
    // Absolute path for the same reason the test calls `/bin/kill`: this
    // script runs with the isolated `PATH`, which contains only the directory
    // it lives in. Long enough that the test finishes first, short enough that
    // a leaked child cannot outlive the CI job.
    writeln!(file, "/bin/sleep 60").expect("write sleeping fake shutdown");
    file.flush().expect("write sleeping fake shutdown");
    drop(file);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .expect("chmod sleeping fake shutdown");
}
