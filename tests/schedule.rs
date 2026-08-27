//! Time arithmetic: `Delay`, `resolve_duration`, `resolve_specific_time`,
//! `format_hms`, and the platform rounding split in `plan_schedule`.
//!
//! DST correctness is the point of this file (SPEC.md section 5 and
//! deviation 7): `resolve_specific_time` is generic over the time zone
//! precisely so real transitions can be exercised without touching the
//! process's own `TZ`, which is `unsafe` to set in this edition.

// `1 * 3600` reads as "one hour" and lines up with the `2 * 60` and `3` beside
// it; clippy's identity_op would have these tests spell the same arithmetic in
// three different shapes, which is exactly the readability the assertions rely
// on to be checkable by eye against SPEC.md.
#![allow(clippy::identity_op)]

mod common;

use chrono::{Duration, NaiveTime, TimeZone, Utc};
use chrono_tz::America::New_York;
use chrono_tz::Australia::Lord_Howe;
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
///
/// The `err.to_string()` comparison below is full-string equality, never
/// `contains`: SPEC.md section 5 says outright "This is the wording, not an
/// illustration of it", and docs/API.md:65-69 duplicates the same `#[error]`
/// string. A substring check would let the boundary values, punctuation, or
/// surrounding wording drift without any test noticing.
#[test]
fn resolve_specific_time_rejects_nonexistent_local_time_in_berlin() {
    let now = Berlin.with_ymd_and_hms(2026, 3, 29, 1, 0, 0).unwrap();
    let target = NaiveTime::from_hms_opt(2, 30, 0).unwrap();

    let err = match resolve_specific_time(target, now) {
        Err(err @ RequestError::NonexistentLocalTime { .. }) => err,
        other => panic!("expected NonexistentLocalTime, got {other:?}"),
    };

    assert_eq!(
        err.to_string(),
        "Local time 02:30 does not exist: the clock jumps from 02:00 to 03:00."
    );
}

/// SPEC.md section 5, the same rule against `America/New_York`, 2026-03-08:
/// the clock jumps from 02:00 to 03:00, so 02:30 never happens that day.
///
/// Full-string equality for the same reason as the Berlin case above: the
/// wording in SPEC.md section 5 is normative, not illustrative.
#[test]
fn resolve_specific_time_rejects_nonexistent_local_time_in_new_york() {
    let now = New_York.with_ymd_and_hms(2026, 3, 8, 1, 0, 0).unwrap();
    let target = NaiveTime::from_hms_opt(2, 30, 0).unwrap();

    let err = match resolve_specific_time(target, now) {
        Err(err @ RequestError::NonexistentLocalTime { .. }) => err,
        other => panic!("expected NonexistentLocalTime, got {other:?}"),
    };

    assert_eq!(
        err.to_string(),
        "Local time 02:30 does not exist: the clock jumps from 02:00 to 03:00."
    );
}

/// SPEC.md section 5, the same rule again but against a gap that is not a
/// whole hour: `Australia/Lord_Howe` springs forward only 30 minutes, from
/// 02:00 to 02:30, on the first Sunday of October (2026-10-04). Verified
/// directly against `chrono_tz`'s own bundled tzdata for this crate (not
/// trusted from any external source): every local wall-clock minute from
/// 02:00 up to (but not including) 02:30 on that date is nonexistent, and
/// 02:30 itself already exists.
///
/// This case exists because every other gap test here happens to be exactly
/// one hour wide. An implementation that hardcodes `gap_end = gap_start +
/// Duration::hours(1)` instead of actually probing for the next valid
/// instant would pass every other test in this file and only fail here,
/// where it would report `03:00` instead of the correct `02:30`.
///
/// On the predicate used to detect "still inside the gap" (see
/// `nonexistent_local_time_error` in `src/schedule.rs`, around the
/// `matches!(tz.from_local_datetime(&probe), LocalResult::Single(_))`
/// checks): it must match only `LocalResult::Single`, never
/// `LocalResult::Ambiguous`. `Ambiguous` means two valid instants share that
/// wall-clock reading -- the fall-back case -- which is a real, resolvable
/// local time, not a gap. But a probe walking outward from a spring-forward
/// gap can, in principle, cross straight into a *different* transition's
/// ambiguous hour before finding a genuinely unique instant (rare, but nights
/// with two transitions close together exist in some zones' history). If the
/// predicate were `is_ok()` or `!= None`, an `Ambiguous` result there would be
/// mistaken for "found the edge of the gap" and stop the search one instant
/// too early, reporting a wrong boundary instead of the true one. Requiring
/// `Single` specifically is what makes the probe keep walking until it lands
/// on wall-clock time that is unambiguously real.
#[test]
fn resolve_specific_time_rejects_nonexistent_local_time_in_lord_howe_half_hour_gap() {
    let now = Lord_Howe.with_ymd_and_hms(2026, 10, 4, 1, 0, 0).unwrap();
    let target = NaiveTime::from_hms_opt(2, 15, 0).unwrap();

    let err = match resolve_specific_time(target, now) {
        Err(err @ RequestError::NonexistentLocalTime { .. }) => err,
        other => panic!("expected NonexistentLocalTime, got {other:?}"),
    };

    assert_eq!(
        err.to_string(),
        "Local time 02:15 does not exist: the clock jumps from 02:00 to 02:30."
    );
}

/// `nonexistent_local_time_error` probes outward from the requested instant
/// for at most `MAX_PROBE_MINUTES` (12h) in each direction before giving up
/// and reporting `naive - 720min` / `naive + 720min` as the gap edges,
/// whatever those actually are. Every gap tested above is far narrower than
/// 12h, so that fallback path has never run in this suite.
///
/// `Pacific/Apia` skipped its entire calendar day 2011-12-30 when it moved
/// west across the international date line (there is no `-11:00` offset that
/// day at all). Verified directly against this crate's own bundled
/// `chrono_tz` data, not trusted from any external source: probing every
/// minute of `Pacific/Apia` from 2011-12-29 through 2011-12-31 shows the
/// last `Single` instant before the jump is 2011-12-29 23:59 and the first
/// one after it is 2011-12-31 00:00 -- a 1441-minute gap, comfortably over
/// the 720-minute probe budget in both directions.
///
/// `now` is set on 2011-12-29 with a target time-of-day already behind it, so
/// `resolve_specific_time` picks *tomorrow* (2011-12-30) as the candidate
/// date and asks for 12:00 on the skipped day -- `naive` inside
/// `nonexistent_local_time_error` is then 2011-12-30T12:00:00, exactly 720
/// minutes from each edge of the 1441-minute gap. Neither probe loop reaches
/// a `Single` result within its budget, so both boundaries take the
/// saturating-fallback values: `gap_start = naive - 720min` = 2011-12-30
/// 00:00, and `gap_end = naive + 720min` = 2011-12-31 00:00. Formatting drops
/// the date, so both render as `00:00` -- a visibly wrong-looking but exactly
/// reproducible message.
///
/// This is a known-imperfect-but-bounded behaviour, not an endorsement of it:
/// the message is misleading (it looks like a zero-width gap) but the
/// function still returns in bounded time instead of looping or panicking.
/// This test exists to PIN that exact output, not to declare it correct, so a
/// rewrite of the probe (e.g. to a binary search) cannot silently change what
/// happens here without this test failing first.
#[test]
fn resolve_specific_time_saturates_probe_budget_on_a_gap_wider_than_12_hours_in_apia() {
    use chrono_tz::Pacific::Apia;

    let now = Apia.with_ymd_and_hms(2011, 12, 29, 13, 0, 0).unwrap();
    let target = NaiveTime::from_hms_opt(12, 0, 0).unwrap();

    let err = match resolve_specific_time(target, now) {
        Err(err @ RequestError::NonexistentLocalTime { .. }) => err,
        other => panic!("expected NonexistentLocalTime, got {other:?}"),
    };

    assert_eq!(
        err.to_string(),
        "Local time 12:00 does not exist: the clock jumps from 00:00 to 00:00."
    );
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

/// SPEC.md section 5, the same rule against `America/New_York`, 2026-11-01:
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

/// SPEC.md deviation 7, the same proof against `America/New_York`, 2026-03-08.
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

    let plan = plan_schedule(Platform::Linux, delay, &now);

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

    let plan = plan_schedule(Platform::MacOs, delay, &now);

    assert_eq!(&plan.argv[1..], &["-h", "09:32"]);
    let expected_effective = Utc
        .with_ymd_and_hms(2024, 6, 1, 9, 32, 0)
        .unwrap()
        .fixed_offset();
    assert_eq!(plan.effective_at, expected_effective);
}

/// SPEC.md section 6: "Windows accepts seconds directly, so `effective_at` ==
/// `requested_at`." No rounding at all: the effective time is 09:31:15.
#[test]
fn windows_rounds_nothing() {
    let now = nine_thirty_and_forty_five_seconds();
    let delay = Delay::new(30).unwrap();

    let plan = plan_schedule(Platform::Windows, delay, &now);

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

    let plan = plan_schedule(Platform::Linux, delay, &now);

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

    let plan = plan_schedule(Platform::MacOs, delay, &now);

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

/// SPEC.md section 5. A target earlier in the day, chosen on the morning after
/// the clock jumped forward, means *tomorrow* -- and tomorrow's occurrence of
/// that time is perfectly ordinary. Resolving today's first and only then
/// asking whether it lies in the future gets this wrong: today's 02:30 never
/// happened, so that lookup fails and the request is refused for a gap the
/// user was never anywhere near.
#[test]
fn resolve_specific_time_for_a_time_earlier_today_on_a_spring_forward_day_uses_tomorrow() {
    let now = Berlin.with_ymd_and_hms(2026, 3, 29, 10, 0, 0).unwrap();
    let target = NaiveTime::from_hms_opt(2, 30, 0).unwrap();

    let delay = resolve_specific_time(target, now)
        .expect("02:30 tomorrow exists; only today's was inside the gap");

    // 10:00 today to 02:30 tomorrow: 16h30m, with no transition in between.
    assert_eq!(delay.seconds(), 16 * 3600 + 30 * 60);
}

/// SPEC.md section 5. Inside the repeated hour, the wall clock says a target
/// later in that hour is still ahead, while the instant the spec picks for an
/// ambiguous time -- the earlier of the two -- has already gone by. The next
/// occurrence is the following day's.
#[test]
fn resolve_specific_time_inside_the_repeated_hour_skips_an_instant_already_past() {
    // 01:15 UTC on 2026-10-25 is the *second* pass through Berlin's 02:15,
    // after the clock has gone back from CEST to CET.
    let now = Utc
        .with_ymd_and_hms(2026, 10, 25, 1, 15, 0)
        .unwrap()
        .with_timezone(&Berlin);
    let target = NaiveTime::from_hms_opt(2, 45, 0).unwrap();

    let delay = resolve_specific_time(target, now).expect("the second 02:45 is half an hour away");

    // The earlier 02:45 was 00:45 UTC, half an hour behind us; the later one is
    // 01:45 UTC, half an hour ahead. "Earlier of the two" only means anything
    // among instants that have not happened yet.
    assert_eq!(
        delay.seconds(),
        30 * 60,
        "inside the repeated hour the next occurrence is the second one, not the next day's"
    );
}
