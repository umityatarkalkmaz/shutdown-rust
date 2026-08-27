//! Time arithmetic. Pure: nothing here reads a clock, spawns a process or
//! touches the operating system -- `now` is always a parameter. That is what
//! makes the DST rules in docs/SPEC.md section 5 testable at all, since the
//! machine running the tests is almost never in a time zone that is mid
//! transition.

use chrono::{DateTime, Duration, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};

/// Longest delay the application will schedule, carried over unchanged from
/// the Python original's `MAX_SHUTDOWN_SECONDS`.
pub const MAX_DELAY_SECONDS: u32 = 86_400;

/// A delay that has already been checked against [`MAX_DELAY_SECONDS`] and is
/// known to be non-zero. Constructing one is the only way to reach the
/// scheduling functions, so an out-of-range delay cannot be represented, let
/// alone sent to the operating system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Delay(u32);

/// Why a requested delay was refused. Every variant is decided inside the
/// application, before any command is built -- see [`crate::backend::ErrorKind`]
/// for the failures that come back from the operating system instead.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RequestError {
    #[error("Please set a time in the future.")]
    NotInFuture,

    #[error("Maximum delay is {MAX_DELAY_SECONDS} seconds ({} hours); {requested} requested.", MAX_DELAY_SECONDS / 3600)]
    TooLong { requested: u64 },

    /// The chosen wall-clock time does not exist on the target date because
    /// the local clock jumps over it. Reported rather than nudged to a
    /// neighbouring instant, so the user learns their input was impossible.
    #[error("Local time {time} does not exist: the clock jumps from {gap_start} to {gap_end}.")]
    NonexistentLocalTime {
        time: String,
        gap_start: String,
        gap_end: String,
    },
}

impl Delay {
    /// Fails with [`RequestError::NotInFuture`] at zero and
    /// [`RequestError::TooLong`] above the maximum.
    ///
    /// # Errors
    ///
    /// Returns [`RequestError::NotInFuture`] when `seconds` is zero, and
    /// [`RequestError::TooLong`] when it exceeds [`MAX_DELAY_SECONDS`].
    ///
    /// # Panics
    ///
    /// Never in practice: the checks above guarantee `seconds` is no larger
    /// than [`MAX_DELAY_SECONDS`], which is itself a `u32`.
    pub fn new(seconds: u64) -> Result<Self, RequestError> {
        if seconds == 0 {
            return Err(RequestError::NotInFuture);
        }
        if seconds > u64::from(MAX_DELAY_SECONDS) {
            return Err(RequestError::TooLong { requested: seconds });
        }
        // The bounds above guarantee this fits: `MAX_DELAY_SECONDS` is a
        // `u32`, and anything larger was already rejected.
        Ok(Delay(u32::try_from(seconds).expect(
            "checked above: seconds <= MAX_DELAY_SECONDS, which is a u32",
        )))
    }

    #[must_use]
    pub fn seconds(self) -> u32 {
        self.0
    }
}

/// Duration mode: hours, minutes and seconds as entered.
///
/// # Errors
///
/// Returns [`RequestError::NotInFuture`] when the total is zero, and
/// [`RequestError::TooLong`] when it exceeds [`MAX_DELAY_SECONDS`].
pub fn resolve_duration(hours: u32, minutes: u32, seconds: u32) -> Result<Delay, RequestError> {
    let total = u64::from(hours) * 3600 + u64::from(minutes) * 60 + u64::from(seconds);
    Delay::new(total)
}

/// Specific-time mode: the next local occurrence of `target`, resolved through
/// the local time zone rather than by subtracting seconds-since-midnight, so a
/// DST transition between `now` and the target changes the answer correctly.
///
/// A target equal to the current minute resolves to tomorrow, matching the
/// original. An ambiguous local time (the hour that repeats when clocks go
/// back) resolves to the earlier of its two instants. A nonexistent one is a
/// [`RequestError::NonexistentLocalTime`].
///
/// Generic over the time zone rather than hard-wired to `Local`, because
/// nothing else makes the two rules above testable: the machine running the
/// tests is not sitting in a DST transition, and moving it into one would mean
/// mutating `TZ`, which is `unsafe` in this edition and racy across the test
/// threads besides. A zone passed in as an argument is neither.
///
/// # Errors
///
/// Returns [`RequestError::NonexistentLocalTime`] when `target` falls inside
/// a spring-forward gap on the candidate day, [`RequestError::NotInFuture`]
/// when no later occurrence of `target` remains after also trying the
/// following day, and [`RequestError::TooLong`] when the resulting delay
/// exceeds [`MAX_DELAY_SECONDS`].
///
/// # Panics
///
/// Never in practice: the internal `next_day` helper calls
/// `NaiveDate::succ_opt`, which only returns `None` at [`NaiveDate::MAX`],
/// a date so far in the future that `now` cannot reach it.
pub fn resolve_specific_time<Tz: TimeZone>(
    target: NaiveTime,
    now: DateTime<Tz>,
) -> Result<Delay, RequestError> {
    let tz = now.timezone();
    let today = now.date_naive();
    let next_day = |d: NaiveDate| {
        d.succ_opt()
            .expect("a date this far from NaiveDate::MAX always has a successor")
    };

    // Which day the user means is a wall-clock question -- "later today" is
    // what a person reads off a clock face -- so it is decided before any
    // instant is resolved. Deciding it afterwards, by resolving today first and
    // seeing whether the result lies in the future, looks equivalent and is
    // not: on the morning of a spring-forward transition today's 02:30 never
    // happened, and that lookup fails before anything notices the user plainly
    // meant tomorrow's, which is an ordinary time.
    let first = if target > now.time() {
        today
    } else {
        next_day(today)
    };

    match candidates_on_date(target, first, &tz) {
        Ok(instants) => {
            if let Some(instant) = instants.into_iter().find(|i| *i > now) {
                return delay_between(now, instant);
            }
            // Every instant that date offers is already behind us. This happens
            // inside the repeated hour, where the wall clock still shows the
            // target as ahead. Fall through to the following day.
            let instants = candidates_on_date(target, next_day(first), &tz)?;
            match instants.into_iter().find(|i| *i > now) {
                Some(instant) => delay_between(now, instant),
                None => Err(RequestError::NotInFuture),
            }
        }
        Err(error) => Err(error),
    }
}

/// Every instant on `date` at which the local clock reads `target`, in
/// chronological order. Usually one; two on the day the clock goes back, when
/// the hour repeats; none at all inside a spring-forward gap, which is an
/// error rather than an empty answer because the user named a time that does
/// not exist and deserves to be told so.
fn candidates_on_date<Tz: TimeZone>(
    target: NaiveTime,
    date: NaiveDate,
    tz: &Tz,
) -> Result<Vec<DateTime<Tz>>, RequestError> {
    let naive = date.and_time(target);
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(dt) => Ok(vec![dt]),
        LocalResult::Ambiguous(earlier, later) => Ok(if earlier <= later {
            vec![earlier, later]
        } else {
            vec![later, earlier]
        }),
        LocalResult::None => Err(nonexistent_local_time_error(target, naive, tz)),
    }
}

fn delay_between<Tz: TimeZone>(
    now: DateTime<Tz>,
    instant: DateTime<Tz>,
) -> Result<Delay, RequestError> {
    let elapsed = (instant - now).num_seconds();
    Delay::new(elapsed.max(0).cast_unsigned())
}

fn nonexistent_local_time_error<Tz: TimeZone>(
    target: NaiveTime,
    naive: NaiveDateTime,
    tz: &Tz,
) -> RequestError {
    // No real jurisdiction has skipped more than a few hours in one
    // transition; twelve is a generous ceiling that still terminates.
    const MAX_PROBE_MINUTES: i64 = 12 * 60;

    // Both edges below are found by bisecting the probe window rather than
    // walking it minute by minute. Bisection is only correct because
    // `LocalResult` is assumed monotone across the window: starting at
    // `naive` (already known non-`Single`, or this function would not have
    // been called) there is one contiguous run of non-`Single` minutes --
    // the gap itself, and possibly an `Ambiguous` hour a probe wanders into
    // right after it (see the Lord Howe test in tests/schedule.rs) -- and
    // then genuinely `Single` minutes from some point on, with no second
    // non-`Single` stretch inside the same window. If tzdata ever placed two
    // transitions close enough together that a 12-hour window straddled
    // both gaps, bisection could jump straight to the far one and report the
    // wrong edge instead of the near one a linear walk would have hit first.
    // No such case is known to exist; this is the assumption the rewrite
    // rests on, unverified by any test.
    //
    // `gap_start` is the earliest nonexistent minute: the smallest backward
    // offset `k` in `1..=MAX_PROBE_MINUTES` at which `naive - k` is `Single`
    // marks the last real minute before the gap, so the gap itself starts one
    // minute later than that, at `naive - (k - 1)`. Saturating fallback if
    // no such `k` turns up within the budget, unchanged from before.
    let gap_start =
        match bisect_first_single(tz, |k| naive - Duration::minutes(k), 1, MAX_PROBE_MINUTES) {
            Some(k) => naive - Duration::minutes(k - 1),
            None => naive - Duration::minutes(MAX_PROBE_MINUTES),
        };

    // `gap_end` is the first existing minute after the gap: the smallest
    // forward offset `k` in `0..=MAX_PROBE_MINUTES` at which `naive + k` is
    // `Single`. Same saturating fallback if the budget runs out first.
    let gap_end =
        match bisect_first_single(tz, |k| naive + Duration::minutes(k), 0, MAX_PROBE_MINUTES) {
            Some(k) => naive + Duration::minutes(k),
            None => naive + Duration::minutes(MAX_PROBE_MINUTES),
        };

    RequestError::NonexistentLocalTime {
        time: target.format("%H:%M").to_string(),
        gap_start: gap_start.format("%H:%M").to_string(),
        gap_end: gap_end.format("%H:%M").to_string(),
    }
}

/// Smallest offset in `lo..=hi` at which `at_offset(offset)` probes to a
/// `LocalResult::Single`, found by bisection instead of a linear scan.
/// `None` if even `at_offset(hi)`, the far edge of the window, is still
/// non-`Single` -- the whole window is inside the gap (or whatever comes
/// right after it). Relies on the monotonicity assumption documented at the
/// call site in `nonexistent_local_time_error`.
fn bisect_first_single<Tz: TimeZone>(
    tz: &Tz,
    at_offset: impl Fn(i64) -> NaiveDateTime,
    lo: i64,
    hi: i64,
) -> Option<i64> {
    let is_single = |k: i64| {
        matches!(
            tz.from_local_datetime(&at_offset(k)),
            LocalResult::Single(_)
        )
    };

    if !is_single(hi) {
        return None;
    }

    let (mut lo, mut hi) = (lo, hi);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if is_single(mid) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    Some(lo)
}

/// `HH:MM:SS`. Hours are not clamped to 24: a target one second in the past
/// resolves to exactly 24 hours away, which renders as `24:00:00`.
#[must_use]
pub fn format_hms(seconds: u32) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let secs = seconds % 60;
    format!("{hours:02}:{minutes:02}:{secs:02}")
}
