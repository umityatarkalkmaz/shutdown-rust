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
    pub fn new(seconds: u64) -> Result<Self, RequestError> {
        if seconds == 0 {
            return Err(RequestError::NotInFuture);
        }
        if seconds > u64::from(MAX_DELAY_SECONDS) {
            return Err(RequestError::TooLong { requested: seconds });
        }
        // The bounds above guarantee this fits: `MAX_DELAY_SECONDS` is a
        // `u32`, and anything larger was already rejected.
        Ok(Delay(seconds as u32))
    }

    pub fn seconds(self) -> u32 {
        self.0
    }
}

/// Duration mode: hours, minutes and seconds as entered.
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
    Delay::new(elapsed.max(0) as u64)
}

fn nonexistent_local_time_error<Tz: TimeZone>(
    target: NaiveTime,
    naive: NaiveDateTime,
    tz: &Tz,
) -> RequestError {
    // No real jurisdiction has skipped more than a few hours in one
    // transition; twelve is a generous ceiling that still terminates.
    const MAX_PROBE_MINUTES: i64 = 12 * 60;

    let mut gap_start = naive;
    for _ in 0..MAX_PROBE_MINUTES {
        let probe = gap_start - Duration::minutes(1);
        if matches!(tz.from_local_datetime(&probe), LocalResult::Single(_)) {
            break;
        }
        gap_start = probe;
    }

    let mut gap_end = naive;
    for _ in 0..MAX_PROBE_MINUTES {
        if matches!(tz.from_local_datetime(&gap_end), LocalResult::Single(_)) {
            break;
        }
        gap_end += Duration::minutes(1);
    }

    RequestError::NonexistentLocalTime {
        time: target.format("%H:%M").to_string(),
        gap_start: gap_start.format("%H:%M").to_string(),
        gap_end: gap_end.format("%H:%M").to_string(),
    }
}

/// `HH:MM:SS`. Hours are not clamped to 24: a target one second in the past
/// resolves to exactly 24 hours away, which renders as `24:00:00`.
pub fn format_hms(seconds: u32) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let secs = seconds % 60;
    format!("{hours:02}:{minutes:02}:{secs:02}")
}
