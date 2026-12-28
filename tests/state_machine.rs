//! Drives `Timer` through the transitions in docs/SPEC.md section 12 against
//! the fake backend from `tests/common/mod.rs`. No test here ever shuts a
//! machine down; the backend only ever returns what the test told it to.

mod common;

#[cfg(unix)]
use std::process::Command;

use chrono::{Duration, Local};

use common::{FakeBackend, make_pending};
use shutdown_timer::app::{CloseAction, Held, Status, Timer};
use shutdown_timer::backend::{
    Armed, CommandError, ErrorKind, Platform, plan_cancel, plan_immediate_fallback,
};

fn not_permitted_error() -> CommandError {
    CommandError {
        kind: ErrorKind::NotPermitted,
        argv: vec!["shutdown".into(), "-h".into(), "+1".into()],
        status: Some(1),
        stderr: "Interactive authentication required.".into(),
    }
}

fn command_failed_error() -> CommandError {
    CommandError {
        kind: ErrorKind::CommandFailed,
        argv: vec!["shutdown".into(), "-h".into(), "+1".into()],
        status: Some(1),
        stderr: "Device or resource busy".into(),
    }
}

fn command_not_found_error() -> CommandError {
    CommandError {
        kind: ErrorKind::CommandNotFound,
        argv: vec!["shutdown".into(), "-h".into(), "+1".into()],
        status: None,
        stderr: String::new(),
    }
}

/// The single most important test in this suite: this is the defect the port
/// exists to fix (SPEC.md section 9 / deviation 2).
#[test]
fn failed_cancel_does_not_return_to_idle() {
    let backend = FakeBackend::new(Platform::Linux);
    let inspector = backend.clone();
    let now = Local::now();
    let pending = make_pending(now, 30, Duration::seconds(60));
    inspector.push_schedule_result(Ok(Armed::os_held()));

    let mut timer = Timer::new(backend);
    timer.confirm(&pending, now);
    assert!(
        matches!(timer.status(), Status::Armed { .. }),
        "precondition failed: a successful schedule must arm the timer"
    );

    let cancel_error = command_failed_error();
    inspector.push_cancel_result(Err(cancel_error.clone()));

    let later = now + Duration::seconds(5);
    let result = timer.cancel(later);

    assert_eq!(
        result,
        Err(cancel_error),
        "a failed cancel must surface the backend's error to the caller"
    );
    assert!(
        matches!(timer.status(), Status::Armed { .. }),
        "a failed cancel must NOT return the UI to idle; state was {:?}",
        timer.status()
    );
    assert_eq!(
        inspector.cancel_call_count(),
        1,
        "the backend's cancel must actually have been attempted exactly once"
    );
    assert_ne!(
        timer.countdown_text(later),
        "--:--:--",
        "the countdown must keep running after a failed cancel, since the machine is still scheduled to shut down"
    );
    assert!(
        timer.error_line().is_some(),
        "the failure must be surfaced somewhere the user can see it"
    );
}

/// SPEC.md section 9: "Cancelling a fallback timer is a separate case and
/// always succeeds." A port that ran the platform cancel command here would
/// fail (correctly -- nothing is scheduled) and then, per the rule above,
/// refuse to leave the armed state, locking the user in.
#[test]
fn cancelling_fallback_timer_runs_no_command_and_cannot_fail() {
    let backend = FakeBackend::new(Platform::Linux);
    let inspector = backend.clone();
    let now = Local::now();
    let pending = make_pending(now, 30, Duration::seconds(60));
    inspector.push_schedule_result(Err(not_permitted_error()));

    let mut timer = Timer::new(backend);
    timer.confirm(&pending, now);
    assert!(
        matches!(
            timer.status(),
            Status::Armed {
                held: Held::Fallback { .. },
                ..
            }
        ),
        "precondition failed: a NotPermitted schedule failure must arm the fallback timer"
    );

    // Deliberately no cancel result queued: if the implementation calls
    // backend.cancel() here at all, the fake panics with a clear message
    // instead of silently succeeding.
    let result = timer.cancel(now + Duration::seconds(1));

    assert!(
        result.is_ok(),
        "cancelling a fallback timer must always succeed"
    );
    assert!(
        matches!(timer.status(), Status::Idle),
        "cancelling a fallback timer must return to idle; state was {:?}",
        timer.status()
    );
    assert_eq!(
        inspector.cancel_call_count(),
        0,
        "cancelling a fallback timer must run no platform command at all"
    );
}

/// SPEC.md deviation 6: on macOS, cancelling means killing the held child
/// process, not running a `shutdown`/`killall` command -- there is nothing
/// for the pure planner to hand the operating system on this platform.
#[test]
fn plan_cancel_has_no_command_for_macos() {
    assert_eq!(
        plan_cancel(Platform::MacOs),
        None,
        "macOS cancellation is not a command; it is terminating the held child process"
    );
}

/// SPEC.md section 7 / API.md `plan_immediate_fallback`: macOS has a second
/// route to an immediate shutdown -- `AppleScript` asking the logged-in session
/// to shut down, which does not need the privilege `shutdown -h now` was
/// denied. This is the pure argv construction only; the retry-after-failure
/// behaviour itself lives in `SystemBackend` and is covered in `exec.rs`.
#[test]
fn plan_immediate_fallback_returns_applescript_argv_for_macos() {
    assert_eq!(
        plan_immediate_fallback(Platform::MacOs),
        Some(vec![
            "osascript".to_string(),
            "-e".to_string(),
            "tell application \"System Events\" to shut down".to_string(),
        ])
    );
}

/// Windows has no second route to an immediate shutdown.
#[test]
fn plan_immediate_fallback_returns_none_for_windows() {
    assert_eq!(plan_immediate_fallback(Platform::Windows), None);
}

/// Linux has no second route to an immediate shutdown either.
#[test]
fn plan_immediate_fallback_returns_none_for_linux() {
    assert_eq!(plan_immediate_fallback(Platform::Linux), None);
}

/// SPEC.md section 10: `CommandNotFound` means there is no command to retry,
/// so it must never become a fallback timer.
#[test]
fn command_not_found_does_not_arm_fallback_timer() {
    let backend = FakeBackend::new(Platform::Linux);
    let inspector = backend.clone();
    let now = Local::now();
    let pending = make_pending(now, 30, Duration::seconds(60));
    inspector.push_schedule_result(Err(command_not_found_error()));

    let mut timer = Timer::new(backend);
    timer.confirm(&pending, now);

    assert!(
        matches!(timer.status(), Status::Idle),
        "CommandNotFound must never become a fallback timer; state was {:?}",
        timer.status()
    );
    assert!(
        timer.error_line().is_some(),
        "the missing-command failure must still be reported to the user"
    );
}

/// SPEC.md section 10: `NotPermitted` is a failure retrying could plausibly
/// fix, so it becomes a fallback timer carrying the real error text.
#[test]
fn not_permitted_failure_arms_fallback_timer_with_real_error_text() {
    let backend = FakeBackend::new(Platform::Linux);
    let inspector = backend.clone();
    let now = Local::now();
    let pending = make_pending(now, 30, Duration::seconds(60));
    let error = not_permitted_error();
    inspector.push_schedule_result(Err(error.clone()));

    let mut timer = Timer::new(backend);
    timer.confirm(&pending, now);

    match timer.status() {
        Status::Armed {
            held: Held::Fallback { kind, message },
            ..
        } => {
            assert_eq!(*kind, ErrorKind::NotPermitted);
            assert!(
                message.contains(&error.stderr),
                "fallback message must carry the real error text ({:?}), got {message:?}",
                error.stderr
            );
        }
        other => panic!("expected an armed fallback timer, got {other:?}"),
    }
}

/// SPEC.md section 10: `CommandFailed` is also a failure retrying could
/// plausibly fix, so it too becomes a fallback timer carrying the real error.
#[test]
fn command_failed_failure_arms_fallback_timer_with_real_error_text() {
    let backend = FakeBackend::new(Platform::Linux);
    let inspector = backend.clone();
    let now = Local::now();
    let pending = make_pending(now, 30, Duration::seconds(60));
    let error = command_failed_error();
    inspector.push_schedule_result(Err(error.clone()));

    let mut timer = Timer::new(backend);
    timer.confirm(&pending, now);

    match timer.status() {
        Status::Armed {
            held: Held::Fallback { kind, message },
            ..
        } => {
            assert_eq!(*kind, ErrorKind::CommandFailed);
            assert!(
                message.contains(&error.stderr),
                "fallback message must carry the real error text ({:?}), got {message:?}",
                error.stderr
            );
        }
        other => panic!("expected an armed fallback timer, got {other:?}"),
    }
}

/// SPEC.md section 12: on the fallback path, firing means the port itself
/// runs the immediate-shutdown command, and its result -- success or failure
/// -- must be surfaced, never swallowed.
#[test]
fn fallback_firing_runs_immediate_command_and_records_failure() {
    let backend = FakeBackend::new(Platform::Linux);
    let inspector = backend.clone();
    let now = Local::now();
    let pending = make_pending(now, 30, Duration::seconds(60));
    inspector.push_schedule_result(Err(command_failed_error()));

    let mut timer = Timer::new(backend);
    timer.confirm(&pending, now);

    let deadline = match timer.status() {
        Status::Armed {
            deadline,
            held: Held::Fallback { .. },
            ..
        } => *deadline,
        other => panic!("expected an armed fallback timer, got {other:?}"),
    };

    let immediate_error = command_failed_error();
    inspector.push_immediate_result(Err(immediate_error));

    timer.tick(deadline + Duration::seconds(1));

    assert_eq!(
        inspector.immediate_call_count(),
        1,
        "the fallback timer firing must run the immediate shutdown command"
    );
    match timer.status() {
        Status::Firing { error, .. } => {
            assert!(
                error.is_some(),
                "the immediate command's failure must be recorded, never swallowed"
            );
        }
        other => panic!("expected Firing once the fallback deadline passed, got {other:?}"),
    }
}

/// SPEC.md section 12: on the OS-scheduled path, firing runs nothing -- the
/// operating system already holds the deadline.
#[test]
fn os_scheduled_firing_runs_no_command() {
    let backend = FakeBackend::new(Platform::Linux);
    let inspector = backend.clone();
    let now = Local::now();
    let pending = make_pending(now, 30, Duration::seconds(60));
    inspector.push_schedule_result(Ok(Armed::os_held()));

    let mut timer = Timer::new(backend);
    timer.confirm(&pending, now);

    let deadline = match timer.status() {
        Status::Armed {
            deadline,
            held: Held::Os,
            ..
        } => *deadline,
        other => panic!("expected an OS-scheduled armed state, got {other:?}"),
    };

    timer.tick(deadline + Duration::seconds(1));

    assert!(matches!(timer.status(), Status::Firing { .. }));
    assert_eq!(
        inspector.immediate_call_count(),
        0,
        "the OS already holds the deadline; the port must not run anything itself"
    );
}

/// SPEC.md section 12: the 120-second grace period has not elapsed yet at
/// 119 seconds, so the state must still be Firing.
#[test]
fn firing_stays_firing_at_119_seconds_past_deadline() {
    let backend = FakeBackend::new(Platform::Linux);
    let inspector = backend.clone();
    let now = Local::now();
    let pending = make_pending(now, 30, Duration::seconds(60));
    inspector.push_schedule_result(Ok(Armed::os_held()));

    let mut timer = Timer::new(backend);
    timer.confirm(&pending, now);
    let deadline = match timer.status() {
        Status::Armed { deadline, .. } => *deadline,
        other => panic!("expected an armed state, got {other:?}"),
    };

    timer.tick(deadline + Duration::seconds(1));
    timer.tick(deadline + Duration::seconds(119));

    assert!(
        matches!(timer.status(), Status::Firing { .. }),
        "119 seconds past the deadline must still be firing; state was {:?}",
        timer.status()
    );
}

/// SPEC.md section 12: "If more than 120 seconds have elapsed since
/// `effective_at` ... Firing -> Idle", with the status line reading
/// "Shutdown did not occur."
#[test]
fn firing_returns_to_idle_after_more_than_120_seconds_past_deadline() {
    let backend = FakeBackend::new(Platform::Linux);
    let inspector = backend.clone();
    let now = Local::now();
    let pending = make_pending(now, 30, Duration::seconds(60));
    inspector.push_schedule_result(Ok(Armed::os_held()));

    let mut timer = Timer::new(backend);
    timer.confirm(&pending, now);
    let deadline = match timer.status() {
        Status::Armed { deadline, .. } => *deadline,
        other => panic!("expected an armed state, got {other:?}"),
    };

    timer.tick(deadline + Duration::seconds(1));
    timer.tick(deadline + Duration::seconds(121));

    assert!(
        matches!(timer.status(), Status::Idle),
        "more than 120 seconds past the deadline must return to idle; state was {:?}",
        timer.status()
    );
    assert_eq!(timer.status_line(), "Shutdown did not occur.");
}

/// SPEC.md section 11 / deviation 9: the countdown is recomputed from a
/// stored deadline instant on every tick, not accumulated one tick at a time,
/// so a single large jump in `now` (standing in for a suspend/resume cycle)
/// is resolved correctly by one `tick` call, without needing to "catch up"
/// through thousands of one-second ticks.
#[test]
fn countdown_tracks_deadline_across_an_irregular_jump_standing_in_for_suspend() {
    let backend = FakeBackend::new(Platform::Linux);
    let inspector = backend.clone();
    let now = Local::now();
    let pending = make_pending(now, 30, Duration::seconds(600));
    inspector.push_schedule_result(Ok(Armed::os_held()));

    let mut timer = Timer::new(backend);
    timer.confirm(&pending, now);

    // Irregular ticks: not a steady one-per-second cadence, including a
    // repeated (duplicate) frame.
    timer.tick(now + Duration::milliseconds(400));
    timer.tick(now + Duration::seconds(3));
    timer.tick(now + Duration::seconds(3));
    assert_eq!(timer.countdown_text(now + Duration::seconds(3)), "00:09:57");

    // One single jump of an hour, standing in for a suspend/resume cycle,
    // resolved by exactly one `tick` call.
    let after_suspend = now + Duration::hours(1);
    timer.tick(after_suspend);

    assert!(
        matches!(timer.status(), Status::Idle),
        "a single tick spanning a suspend must resolve directly against the stored \
         deadline (600s past `now`, so ~50 minutes before the jump lands, which is \
         far past the 120s grace period); state was {:?} instead",
        timer.status()
    );
}

/// SPEC.md section 12: "Countdown reads 00:00:00. It does not run negative."
#[test]
fn countdown_never_runs_negative_past_the_deadline() {
    let backend = FakeBackend::new(Platform::Linux);
    let inspector = backend.clone();
    let now = Local::now();
    let pending = make_pending(now, 30, Duration::seconds(10));
    inspector.push_schedule_result(Ok(Armed::os_held()));

    let mut timer = Timer::new(backend);
    timer.confirm(&pending, now);
    let deadline = match timer.status() {
        Status::Armed { deadline, .. } => *deadline,
        other => panic!("expected an armed state, got {other:?}"),
    };

    // Still within the 120s firing window, well past the deadline.
    let far_past = deadline + Duration::seconds(50);
    timer.tick(far_past);

    assert_eq!(timer.countdown_text(far_past), "00:00:00");
}

/// SPEC.md section 12: "--:--:--" is the idle placeholder specifically, not
/// something an armed timer can also show.
#[test]
fn countdown_reads_dashes_only_while_idle() {
    let backend = FakeBackend::new(Platform::Linux);
    let inspector = backend.clone();
    let now = Local::now();

    let mut timer = Timer::new(backend);
    assert_eq!(
        timer.countdown_text(now),
        "--:--:--",
        "a fresh, never-armed timer must read the idle placeholder"
    );

    let pending = make_pending(now, 30, Duration::seconds(60));
    inspector.push_schedule_result(Ok(Armed::os_held()));
    timer.confirm(&pending, now);

    assert_ne!(
        timer.countdown_text(now),
        "--:--:--",
        "an armed timer must show a real countdown, never the idle placeholder"
    );
}

/// SPEC.md section 12, "Window close while armed": closing while armed must
/// ask for confirmation rather than closing outright.
#[test]
fn close_action_while_armed_asks_for_confirmation() {
    let backend = FakeBackend::new(Platform::Linux);
    let inspector = backend.clone();
    let now = Local::now();
    let pending = make_pending(now, 30, Duration::seconds(60));
    inspector.push_schedule_result(Ok(Armed::os_held()));

    let mut timer = Timer::new(backend);
    timer.confirm(&pending, now);

    match timer.close_action() {
        CloseAction::Confirm { message } => assert_ne!(message, ""),
        CloseAction::Close => {
            panic!("closing while armed must ask for confirmation, not close silently")
        }
    }
}

/// SPEC.md section 12: on macOS the close warning names the real pid of the
/// held child process, taken from `Armed::pid()`, not generic instructions.
#[cfg(unix)]
#[test]
fn close_action_on_macos_names_the_real_pid() {
    let backend = FakeBackend::new(Platform::MacOs);
    let inspector = backend.clone();
    let now = Local::now();
    let pending = make_pending(now, 30, Duration::seconds(60));

    let child = Command::new("sleep")
        .arg("5")
        .spawn()
        .expect("spawn a harmless long-lived process");
    let pid = child.id();
    inspector.push_schedule_result(Ok(Armed::holding(child)));

    let mut timer = Timer::new(backend);
    timer.confirm(&pending, now);

    match timer.close_action() {
        CloseAction::Confirm { message } => {
            assert!(
                message.contains(&pid.to_string()),
                "the macOS close warning must name the real child pid ({pid}), got: {message}"
            );
        }
        CloseAction::Close => panic!("closing while armed must ask for confirmation"),
    }
}

/// SPEC.md section 10: a fallback deadline that passed while nothing could run
/// (the machine was asleep) is over. Without this rule the first frame after
/// resume powers the machine off, hours late and without a warning.
#[test]
fn a_fallback_deadline_missed_by_more_than_the_grace_period_never_shuts_down() {
    let backend = FakeBackend::new(Platform::Windows);
    let inspector = backend.clone();
    let now = Local::now();
    let pending = make_pending(now, 1800, Duration::seconds(1800));
    inspector.push_schedule_result(Err(command_failed_error()));

    let mut timer = Timer::new(backend);
    timer.confirm(&pending, now);
    timer.tick(now + Duration::hours(9));

    assert_eq!(inspector.immediate_call_count(), 0);
    assert!(matches!(timer.status(), Status::Idle));
    assert_eq!(timer.status_line(), "Shutdown did not occur.");
    let error = timer
        .error_line()
        .expect("the user must be told why nothing happened");
    assert!(error.contains("skipped"), "{error}");
}

/// The other side of the same rule: a late frame, or a short sleep, inside the
/// grace period still shuts down.
#[test]
fn a_fallback_deadline_missed_by_less_than_the_grace_period_still_shuts_down() {
    let backend = FakeBackend::new(Platform::Windows);
    let inspector = backend.clone();
    let now = Local::now();
    let pending = make_pending(now, 1800, Duration::seconds(1800));
    inspector.push_schedule_result(Err(command_failed_error()));
    inspector.push_immediate_result(Ok(()));

    let mut timer = Timer::new(backend);
    timer.confirm(&pending, now);
    timer.tick(now + Duration::seconds(1800 + 120));

    assert_eq!(inspector.immediate_call_count(), 1);
}

/// SPEC.md section 12, "Window close while armed": the fallback timer lives in
/// this window. Saying "the shutdown will proceed" there is the opposite of
/// what happens.
#[test]
fn closing_during_a_fallback_timer_says_that_the_shutdown_will_not_happen() {
    for platform in [Platform::Windows, Platform::Linux, Platform::MacOs] {
        let backend = FakeBackend::new(platform);
        let inspector = backend.clone();
        let now = Local::now();
        inspector.push_schedule_result(Err(command_failed_error()));

        let mut timer = Timer::new(backend);
        timer.confirm(&make_pending(now, 30, Duration::seconds(60)), now);

        match timer.close_action() {
            CloseAction::Confirm { message } => {
                assert!(message.contains("will not shut down"), "{message}");
                assert!(!message.contains("will proceed"), "{message}");
            }
            CloseAction::Close => panic!("closing drops the timer, so it must be confirmed"),
        }
    }
}
