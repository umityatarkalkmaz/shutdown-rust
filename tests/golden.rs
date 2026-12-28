//! The recorded Python behaviour, replayed against the pure planning
//! functions in `backend` and the pure arithmetic in `schedule`.
//!
//! Only the parts of the recording that the port carries over unchanged are
//! asserted here. Where the port deliberately differs (macOS's rounding, its
//! zero-seconds case, its `killall` cancellation) the deviation is tested in
//! `state_machine.rs` or `schedule.rs` instead, citing the SPEC.md section 13
//! item it corresponds to -- weakening this file to match old, wrong
//! behaviour would defeat the point of it.

mod common;

use chrono::{DateTime, Duration, Local, NaiveDate, NaiveTime, TimeZone, Utc};

use common::{
    FakeBackend, assert_argv_tail_matches, load_fixture, make_pending, recorded_argv, scenario,
};
use shutdown_timer::app::{Held, Status, Timer};
use shutdown_timer::backend::{
    CommandError, ErrorKind, Platform, classify, plan_cancel, plan_immediate, plan_schedule,
};
use shutdown_timer::schedule::{Delay, format_hms, resolve_specific_time};

/// A fixed instant, not the real clock: `plan_schedule`'s Windows and Linux
/// argv do not depend on `now` at all, and using a fixed anchor rather than
/// `Local::now()` keeps this test deterministic regardless of when it runs.
fn fixed_now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2024, 1, 1, 9, 30, 0).unwrap()
}

/// `schedule_shutdown_valid_seconds.json`: Windows argv is carried over
/// unchanged (seconds passed straight through, no rounding needed).
#[test]
fn plan_schedule_windows_argv_matches_recorded_python_behaviour() {
    let fixtures = load_fixture("schedule_shutdown_valid_seconds.json");
    let now = fixed_now();
    // The fixture set includes a zero-second case because the Python *library*
    // accepts one; its GUI does not, and neither does this port -- `Delay`
    // cannot hold zero (SPEC.md section 3), so `plan_schedule` can never be
    // handed one. Asserted here rather than passed over, so the fixture this
    // loop skips is accounted for instead of quietly ignored.
    assert!(
        Delay::new(0).is_err(),
        "a zero delay must be refused, which is why the 0s fixture is not compared below"
    );
    for seconds in [1u32, 30, 59, 60, 61, 3600, 86400] {
        let name = format!("schedule_shutdown_Windows_{seconds}s");
        let case = scenario(&fixtures, &name);
        let expected = recorded_argv(case, "fake_shutdown_argv_lines");

        let delay = Delay::new(u64::from(seconds)).expect("valid delay");
        let plan = plan_schedule(Platform::Windows, delay, &now);

        assert_argv_tail_matches(&plan.argv, &expected);
    }
}

/// `schedule_shutdown_valid_seconds.json`: Linux's `ceil(seconds / 60)`
/// minute rounding is carried over unchanged from the Python original -- see
/// SPEC.md section 7, "Linux": the port's rule and the recording agree.
#[test]
fn plan_schedule_linux_argv_matches_recorded_python_behaviour() {
    let fixtures = load_fixture("schedule_shutdown_valid_seconds.json");
    let now = fixed_now();
    // The fixture set includes a zero-second case because the Python *library*
    // accepts one; its GUI does not, and neither does this port -- `Delay`
    // cannot hold zero (SPEC.md section 3), so `plan_schedule` can never be
    // handed one. Asserted here rather than passed over, so the fixture this
    // loop skips is accounted for instead of quietly ignored.
    assert!(
        Delay::new(0).is_err(),
        "a zero delay must be refused, which is why the 0s fixture is not compared below"
    );
    for seconds in [1u32, 30, 59, 60, 61, 3600, 86400] {
        let name = format!("schedule_shutdown_Linux_{seconds}s");
        let case = scenario(&fixtures, &name);
        let expected = recorded_argv(case, "fake_shutdown_argv_lines");

        let delay = Delay::new(u64::from(seconds)).expect("valid delay");
        let plan = plan_schedule(Platform::Linux, delay, &now);

        assert_argv_tail_matches(&plan.argv, &expected);
    }
}

/// `trigger_immediate_shutdown.json`: the immediate-shutdown argv is
/// identical across the port and the original on both Unix platforms --
/// including Darwin, where the *scheduling* rounding differs but the
/// immediate command (`shutdown -h now`) does not. Windows is the next test.
#[test]
fn plan_immediate_matches_recorded_python_behaviour_on_unix() {
    let fixtures = load_fixture("trigger_immediate_shutdown.json");
    let cases = [
        (
            Platform::Linux,
            "trigger_immediate_shutdown_Linux_fake_exit0",
        ),
        (
            Platform::MacOs,
            "trigger_immediate_shutdown_Darwin_fake_exit0",
        ),
    ];
    for (platform, name) in cases {
        let case = scenario(&fixtures, name);
        let expected = recorded_argv(case, "fake_shutdown_argv_lines");

        let argv = plan_immediate(platform);

        assert_argv_tail_matches(&argv, &expected);
    }
}

/// SPEC.md deviation 13: Windows closes open programs by force when the
/// time-out is above zero, and does not when it is zero. The original leaves
/// `/f` out of the zero case, so a program with unsaved work can block the
/// in-app timer's shutdown. The port adds `/f` and changes nothing else.
#[test]
fn plan_immediate_forces_programs_closed_on_windows_unlike_the_original() {
    let fixtures = load_fixture("trigger_immediate_shutdown.json");
    let case = scenario(&fixtures, "trigger_immediate_shutdown_Windows_fake_exit0");
    let recorded = recorded_argv(case, "fake_shutdown_argv_lines");
    assert_eq!(recorded, ["/s", "/t", "0"]);

    let argv = plan_immediate(Platform::Windows);

    assert_eq!(argv, ["shutdown", "/s", "/f", "/t", "0"]);
}

/// `cancel_shutdown.json`: Windows and Linux cancellation commands are
/// carried over unchanged. macOS is not compared here -- the Python original
/// used `killall shutdown` (SPEC.md deviation 6), which the port deliberately
/// does not replicate; see `state_machine.rs::plan_cancel_has_no_command_for_macos`.
#[test]
fn plan_cancel_matches_recorded_python_behaviour_for_windows_and_linux() {
    let fixtures = load_fixture("cancel_shutdown.json");
    let cases = [
        (Platform::Windows, "cancel_shutdown_Windows_fake_exit0"),
        (Platform::Linux, "cancel_shutdown_Linux_fake_exit0"),
    ];
    for (platform, name) in cases {
        let case = scenario(&fixtures, name);
        let expected = recorded_argv(case, "fake_shutdown_argv_lines");

        let argv = plan_cancel(platform)
            .unwrap_or_else(|| panic!("{platform:?} must have a cancel command"));

        assert_argv_tail_matches(&argv, &expected);
    }
}

/// `gui_specific_time.json`'s `total_seconds`/`display_text_HH_MM_SS` pair is
/// a fixed integer and a pure function of it -- not clock-relative, per the
/// fixtures README -- so it is asserted directly, including the "24:00:00"
/// case (surprise #3 in the README, SPEC.md section 13's "hours are not
/// clamped" language).
#[test]
fn format_hms_matches_recorded_python_gui_display_text() {
    let fixtures = load_fixture("gui_specific_time.json");
    for case in &fixtures {
        let total_seconds = u32::try_from(
            case["observed"]["total_seconds"]
                .as_u64()
                .expect("total_seconds must be present"),
        )
        .expect("fixture total_seconds fits in a u32 (bounded by a 24-hour day)");
        let expected = case["observed"]["display_text_HH_MM_SS"]
            .as_str()
            .expect("display_text_HH_MM_SS must be present");

        assert_eq!(
            format_hms(total_seconds),
            expected,
            "scenario {} did not match the recorded display text",
            case["name"]
        );
    }
}

fn naive_time_from_seconds_of_day(total: i64) -> NaiveTime {
    let h = (total / 3600) % 24;
    let m = (total % 3600) / 60;
    let s = total % 60;
    // `total` is always a fixture's non-negative `secs_now`, so the modulo
    // arithmetic above keeps h/m/s non-negative and within their normal
    // ranges.
    NaiveTime::from_hms_opt(
        u32::try_from(h).expect("seconds-of-day arithmetic keeps h non-negative"),
        u32::try_from(m).expect("seconds-of-day arithmetic keeps m non-negative"),
        u32::try_from(s).expect("seconds-of-day arithmetic keeps s non-negative"),
    )
    .expect("valid seconds-of-day value")
}

/// `gui_specific_time.json`: the port's `resolve_specific_time` must agree
/// with the Python original's seconds-since-midnight arithmetic on an
/// ordinary day with no DST transition in it -- which is exactly what these
/// five scenarios are, reconstructed from the fixture's already-captured
/// `secs_now` integer rather than a live clock read. This includes the
/// "target equals now to the second" case, where the original's strict `>`
/// comparison rolls over to tomorrow (surprise #3) -- carried over
/// unchanged, per the doc comment on `resolve_specific_time` ("matching the
/// original").
#[test]
fn resolve_specific_time_matches_recorded_python_gui_arithmetic() {
    let fixtures = load_fixture("gui_specific_time.json");
    let anchor = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    for case in &fixtures {
        let secs_now = case["observed"]["secs_now"]
            .as_i64()
            .expect("secs_now must be present");
        let total_seconds = case["observed"]["total_seconds"]
            .as_i64()
            .expect("total_seconds must be present");
        let target_hms = case["input"]["target_time_h_m_s"]
            .as_array()
            .expect("target_time_h_m_s must be present");
        let target = NaiveTime::from_hms_opt(
            u32::try_from(target_hms[0].as_u64().unwrap()).expect("target hour fits in u32"),
            u32::try_from(target_hms[1].as_u64().unwrap()).expect("target minute fits in u32"),
            u32::try_from(target_hms[2].as_u64().unwrap()).expect("target second fits in u32"),
        )
        .expect("valid target time");

        let now = Utc.from_utc_datetime(&anchor.and_time(naive_time_from_seconds_of_day(secs_now)));

        let delay = resolve_specific_time(target, now)
            .unwrap_or_else(|e| panic!("scenario {} should resolve, got {e:?}", case["name"]));

        assert_eq!(
            u64::from(delay.seconds()),
            total_seconds.cast_unsigned(),
            "scenario {} did not match the recorded Python arithmetic",
            case["name"]
        );
    }
}

// --- classify(): SPEC.md section 8's real stderr strings -----------------

/// SPEC.md section 8: "systemd (Linux): 'Access denied' and 'Interactive
/// authentication required'".
#[test]
fn classify_recognises_systemd_access_denied() {
    let stderr = "Failed to schedule shutdown: Access denied";
    assert_eq!(
        classify(Platform::Linux, Some(1), stderr),
        ErrorKind::NotPermitted
    );
}

/// SPEC.md section 8, the other systemd substring.
#[test]
fn classify_recognises_systemd_interactive_authentication_required() {
    let stderr = "Interactive authentication required.";
    assert_eq!(
        classify(Platform::Linux, Some(1), stderr),
        ErrorKind::NotPermitted
    );
}

/// SPEC.md section 8: "BSD (macOS): 'NOT super-user'".
#[test]
fn classify_recognises_bsd_not_super_user() {
    let stderr = "shutdown: NOT super-user";
    assert_eq!(
        classify(Platform::MacOs, Some(1), stderr),
        ErrorKind::NotPermitted
    );
}

/// SPEC.md section 8: "On Windows, exit code 5 (`ERROR_ACCESS_DENIED`) is a
/// genuine, reliable signal" -- reliable regardless of stderr text, since
/// nothing about Windows's signal is text-based.
#[test]
fn classify_recognises_windows_exit_code_5() {
    assert_eq!(
        classify(Platform::Windows, Some(5), ""),
        ErrorKind::NotPermitted
    );
}

/// SPEC.md section 8: "This matching is locale-sensitive and will
/// misclassify errors when the system is configured in a non-English
/// locale." A German rendering of "access denied" must NOT be recognised --
/// the heuristic must fall back to `CommandFailed` rather than guessing.
#[test]
fn classify_falls_back_to_command_failed_for_non_english_stderr() {
    let stderr = "Der Vorgang wurde von einer Richtlinie des Systemadministrators eingeschränkt: Zugriff verweigert";
    assert_eq!(
        classify(Platform::Linux, Some(1), stderr),
        ErrorKind::CommandFailed,
        "a non-English stderr must not be guessed at; it must fall back to CommandFailed"
    );
}

/// SPEC.md section 8: "No behaviour is allowed to depend on [`NotPermitted`]
/// detection being reliable. It changes only the wording shown to the user."
/// Two schedule failures that differ only in `kind` -- one genuinely
/// `NotPermitted`, one merely `CommandFailed` with identical stderr text --
/// must drive the state machine identically.
#[test]
fn fallback_behaviour_does_not_depend_on_notpermitted_vs_commandfailed_distinction() {
    fn arm_with(kind: ErrorKind) -> Timer<FakeBackend> {
        let backend = FakeBackend::new(Platform::Linux);
        let inspector = backend.clone();
        let now: DateTime<Local> = Local::now();
        let pending = make_pending(now, 30, Duration::seconds(60));
        inspector.push_schedule_result(Err(CommandError {
            kind,
            argv: vec!["shutdown".into(), "-h".into(), "+1".into()],
            status: Some(1),
            stderr: "identical failure text either way".into(),
        }));

        let mut timer = Timer::new(backend);
        timer.confirm(&pending, now);
        timer
    }

    let not_permitted = arm_with(ErrorKind::NotPermitted);
    let command_failed = arm_with(ErrorKind::CommandFailed);

    for timer in [&not_permitted, &command_failed] {
        assert!(
            matches!(
                timer.status(),
                Status::Armed {
                    held: Held::Fallback { .. },
                    ..
                }
            ),
            "expected an armed fallback timer regardless of classification, got {:?}",
            timer.status()
        );
    }
    assert_eq!(
        not_permitted.status_line(),
        command_failed.status_line(),
        "the fallback status line must not depend on the NotPermitted/CommandFailed distinction"
    );
    assert_eq!(not_permitted.is_locked(), command_failed.is_locked());
}
