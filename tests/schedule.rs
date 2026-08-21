//! Time arithmetic: `Delay`, `resolve_duration`, `resolve_specific_time`,
//! `format_hms`, and the platform rounding split in `plan_schedule`.
//!
//! DST correctness is the point of this file (SPEC.md section 5 and
//! deviation 7): `resolve_specific_time` is generic over the time zone
//! precisely so real transitions can be exercised without touching the
//! process's own `TZ`, which is `unsafe` to set in this edition.

mod common;

use chrono::{Duration, NaiveTime, TimeZone, Utc};
use chrono_tz::America::New_York;
use chrono_tz::Europe::Berlin;

use shutdown_timer::backend::{Platform, plan_schedule};
use shutdown_timer::schedule::{
    Delay, MAX_DELAY_SECONDS, RequestError, format_hms, resolve_duration, resolve_specific_time,
};

// --- Delay boundaries ------------------------------------------------------

/// SPEC.md section 3: the 86400-second limit is the maximum *accepted*
/// value, not the first rejected one.
#[test]
fn delay_new_accepts_max_delay_seconds() {
    assert!(Delay::new(u64::from(MAX_DELAY_SECONDS)).is_ok());
}

/// SPEC.md section 3: one second past the limit must be rejected.
#[test]
fn delay_new_rejects_one_more_than_max_delay_seconds() {
    let result = Delay::new(u64::from(MAX_DELAY_SECONDS) + 1);
    assert_eq!(
        result,
        Err(RequestError::TooLong {
            requested: u64::from(MAX_DELAY_SECONDS) + 1
        })
    );
}

/// SPEC.md section 4: "A duration of zero seconds is rejected."
#[test]
fn delay_new_rejects_zero_seconds() {
    assert_eq!(Delay::new(0), Err(RequestError::NotInFuture));
}

// --- resolve_duration -------------------------------------------------------

/// SPEC.md section 4: "The requested duration is H * 3600 + M * 60 + S."
#[test]
fn resolve_duration_sums_hours_minutes_and_seconds() {
    let delay = resolve_duration(1, 2, 3).expect("1h2m3s is a valid duration");
    assert_eq!(delay.seconds(), 1 * 3600 + 2 * 60 + 3);
}

/// SPEC.md section 4, same rule as `Delay::new(0)` but reached through the
/// duration-mode entry point.
#[test]
fn resolve_duration_of_zero_is_rejected() {
    assert_eq!(resolve_duration(0, 0, 0), Err(RequestError::NotInFuture));
}

/// SPEC.md section 3: exactly the maximum is fine even composed from H/M/S.
#[test]
fn resolve_duration_accepts_exactly_max_delay_seconds() {
    let delay = resolve_duration(24, 0, 0).expect("24h is exactly the maximum");
    assert_eq!(delay.seconds(), MAX_DELAY_SECONDS);
}

/// SPEC.md section 3: composed H/M/S that exceeds the maximum must still be
/// rejected, exactly like a raw `Delay::new` above the limit.
#[test]
fn resolve_duration_rejects_more_than_max_delay_seconds() {
    let requested = 25u64 * 3600;
    assert_eq!(
        resolve_duration(25, 0, 0),
        Err(RequestError::TooLong { requested })
    );
}

// --- Nonexistent local times (DST spring forward) --------------------------

/// SPEC.md section 5: "When the user selects a nonexistent time, reject the
/// request." Europe/Berlin, 2026-03-29: the clock jumps from 02:00 to 03:00,
/// so 02:30 never happens that day.
#[test]
fn resolve_specific_time_rejects_nonexistent_local_time_in_berlin() {
    let now = Berlin.with_ymd_and_hms(2026, 3, 29, 1, 0, 0).unwrap();
    let target = NaiveTime::from_hms_opt(2, 30, 0).unwrap();

    match resolve_specific_time(target, now) {
        Err(RequestError::NonexistentLocalTime { .. }) => {}
        other => panic!("expected NonexistentLocalTime, got {other:?}"),
    }
}

/// SPEC.md section 5, the same rule against America/New_York, 2026-03-08:
/// the clock jumps from 02:00 to 03:00, so 02:30 never happens that day.
#[test]
fn resolve_specific_time_rejects_nonexistent_local_time_in_new_york() {
    let now = New_York.with_ymd_and_hms(2026, 3, 8, 1, 0, 0).unwrap();
    let target = NaiveTime::from_hms_opt(2, 30, 0).unwrap();

    match resolve_specific_time(target, now) {
        Err(RequestError::NonexistentLocalTime { .. }) => {}
        other => panic!("expected NonexistentLocalTime, got {other:?}"),
    }
}

// --- Ambiguous local times (DST fall back) ----------------------------------

/// SPEC.md section 5: "When the user selects an ambiguous time, use the
/// earlier of the two instants." Europe/Berlin, 2026-10-25: 02:00-03:00
/// happens twice; the earlier occurrence is at UTC+2 (CEST).
#[test]
fn resolve_specific_time_ambiguous_berlin_resolves_to_earlier_instant() {
    let now = Berlin.with_ymd_and_hms(2026, 10, 25, 0, 0, 0).unwrap();
    let target = NaiveTime::from_hms_opt(2, 30, 0).unwrap();

    let delay = resolve_specific_time(target, now).expect("ambiguous time must resolve, not error");

    // Verified against the earlier (fold=0, CEST) occurrence, not the later
    // (fold=1, CET) one, which would be 12600s away instead.
    assert_eq!(delay.seconds(), 9_000);
}

/// SPEC.md section 5, the same rule against America/New_York, 2026-11-01:
/// 01:00-02:00 happens twice; the earlier occurrence is at UTC-4 (EDT).
#[test]
fn resolve_specific_time_ambiguous_new_york_resolves_to_earlier_instant() {
    let now = New_York.with_ymd_and_hms(2026, 11, 1, 0, 0, 0).unwrap();
    let target = NaiveTime::from_hms_opt(1, 30, 0).unwrap();

    let delay = resolve_specific_time(target, now).expect("ambiguous time must resolve, not error");

    // Verified against the earlier (fold=0, EDT) occurrence, not the later
    // (fold=1, EST) one, which would be 9000s away instead.
    assert_eq!(delay.seconds(), 5_400);
}

// --- DST transition between now and target: proving the naive arithmetic wrong --

/// SPEC.md deviation 7: seconds-since-midnight subtraction (what the Python
/// original does) is wrong whenever a DST transition falls between `now` and
/// the target. Europe/Berlin, 2026-03-29, now=01:00 and target=03:30 (both
/// outside the skipped hour, so both exist): naive subtraction says 9000s;
/// the real elapsed wall-clock time, because an hour was skipped in between,
/// is 5400s -- exactly 3600 seconds less.
#[test]
fn resolve_specific_time_across_berlin_spring_forward_differs_from_naive_subtraction_by_one_hour() {
    let now = Berlin.with_ymd_and_hms(2026, 3, 29, 1, 0, 0).unwrap();
    let target = NaiveTime::from_hms_opt(3, 30, 0).unwrap();

    let delay = resolve_specific_time(target, now)
        .expect("target exists; the gap is 02:00-03:00, not this");

    let naive_seconds_of_day_subtraction: i64 = (3 * 3600 + 30 * 60) - (1 * 3600);
    let real_seconds = i64::from(delay.seconds());

    assert_eq!(
        naive_seconds_of_day_subtraction - real_seconds,
        3600,
        "a DST spring-forward between now and target must shorten the real delay by exactly \
         one hour relative to naive seconds-of-day subtraction; naive={naive_seconds_of_day_subtraction} real={real_seconds}"
    );
}

/// SPEC.md deviation 7, the same proof against America/New_York, 2026-03-08.
#[test]
fn resolve_specific_time_across_new_york_spring_forward_differs_from_naive_subtraction_by_one_hour()
{
    let now = New_York.with_ymd_and_hms(2026, 3, 8, 1, 0, 0).unwrap();
    let target = NaiveTime::from_hms_opt(3, 30, 0).unwrap();

    let delay = resolve_specific_time(target, now)
        .expect("target exists; the gap is 02:00-03:00, not this");

    let naive_seconds_of_day_subtraction: i64 = (3 * 3600 + 30 * 60) - (1 * 3600);
    let real_seconds = i64::from(delay.seconds());

    assert_eq!(
        naive_seconds_of_day_subtraction - real_seconds,
        3600,
        "a DST spring-forward between now and target must shorten the real delay by exactly \
         one hour relative to naive seconds-of-day subtraction; naive={naive_seconds_of_day_subtraction} real={real_seconds}"
    );
}

// --- The rounding split (SPEC.md section 6) ---------------------------------

fn nine_thirty_and_forty_five_seconds() -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2024, 6, 1, 9, 30, 45).unwrap()
}

/// SPEC.md section 6: "Linux rounds the duration... a 30-second request
/// rounds to ceil(30/60) = 1 minute, so the shutdown fires at 09:31:45."
#[test]
fn linux_rounds_the_duration_up_to_whole_minutes() {
    let now = nine_thirty_and_forty_five_seconds();
    let delay = Delay::new(30).unwrap();

    let plan = plan_schedule(Platform::Linux, delay, now);

    assert_eq!(&plan.argv[1..], &["-h", "+1"]);
    assert_eq!(
        plan.effective_at,
        (now + Duration::seconds(60)).fixed_offset()
    );
}

/// SPEC.md section 6: "macOS rounds the deadline... a 30-second request
/// targets 09:31:15, which rounds up to 09:32:00."
#[test]
fn macos_rounds_the_deadline_up_to_next_whole_minute() {
    let now = nine_thirty_and_forty_five_seconds();
    let delay = Delay::new(30).unwrap();

    let plan = plan_schedule(Platform::MacOs, delay, now);

    assert_eq!(&plan.argv[1..], &["-h", "09:32"]);
    let expected_effective = Utc
        .with_ymd_and_hms(2024, 6, 1, 9, 32, 0)
        .unwrap()
        .fixed_offset();
    assert_eq!(plan.effective_at, expected_effective);
}

/// SPEC.md section 6: "Windows accepts seconds directly, so effective_at ==
/// requested_at." No rounding at all: the effective time is 09:31:15.
#[test]
fn windows_rounds_nothing() {
    let now = nine_thirty_and_forty_five_seconds();
    let delay = Delay::new(30).unwrap();

    let plan = plan_schedule(Platform::Windows, delay, now);

    assert_eq!(&plan.argv[1..], &["/s", "/t", "30"]);
    assert_eq!(plan.effective_at, plan.requested_at);
    let expected = Utc
        .with_ymd_and_hms(2024, 6, 1, 9, 31, 15)
        .unwrap()
        .fixed_offset();
    assert_eq!(plan.effective_at, expected);
}

/// SPEC.md section 6: never rounding down also means never rounding a
/// delay that is already a whole number of minutes up to the next one.
#[test]
fn linux_delay_of_exactly_one_minute_is_not_pushed_to_two_minutes() {
    let now = Utc.with_ymd_and_hms(2024, 6, 1, 9, 30, 0).unwrap();
    let delay = Delay::new(60).unwrap();

    let plan = plan_schedule(Platform::Linux, delay, now);

    assert_eq!(&plan.argv[1..], &["-h", "+1"]);
    assert_eq!(
        plan.effective_at,
        (now + Duration::seconds(60)).fixed_offset()
    );
}

/// The macOS analogue: a deadline that already lands exactly on a whole
/// minute must not be pushed forward to the next one.
#[test]
fn macos_deadline_already_on_a_minute_boundary_is_not_pushed_forward() {
    let now = Utc.with_ymd_and_hms(2024, 6, 1, 9, 30, 0).unwrap();
    let delay = Delay::new(60).unwrap(); // requested_at = 09:31:00 exactly

    let plan = plan_schedule(Platform::MacOs, delay, now);

    assert_eq!(&plan.argv[1..], &["-h", "09:31"]);
    assert_eq!(plan.effective_at, plan.requested_at);
}

// --- format_hms --------------------------------------------------------------

/// SPEC.md section 11 doc comment: "Hours are not clamped to 24: a target
/// one second in the past resolves to exactly 24 hours away, which renders
/// as 24:00:00."
#[test]
fn format_hms_of_86400_seconds_is_24_00_00_not_clamped() {
    assert_eq!(format_hms(86_400), "24:00:00");
}
