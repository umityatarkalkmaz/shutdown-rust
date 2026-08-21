//! Time arithmetic. Pure: nothing here reads a clock, spawns a process or
//! touches the operating system -- `now` is always a parameter. That is what
//! makes the DST rules in docs/SPEC.md section 5 testable at all, since the
//! machine running the tests is almost never in a time zone that is mid
//! transition.

use chrono::{DateTime, Local, NaiveTime};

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
    pub fn new(_seconds: u64) -> Result<Self, RequestError> {
        unimplemented!()
    }

    pub fn seconds(self) -> u32 {
        self.0
    }
}

/// Duration mode: hours, minutes and seconds as entered.
pub fn resolve_duration(_hours: u32, _minutes: u32, _seconds: u32) -> Result<Delay, RequestError> {
    unimplemented!()
}

/// Specific-time mode: the next local occurrence of `target`, resolved through
/// the local time zone rather than by subtracting seconds-since-midnight, so a
/// DST transition between `now` and the target changes the answer correctly.
///
/// A target equal to the current minute resolves to tomorrow, matching the
/// original. An ambiguous local time (the hour that repeats when clocks go
/// back) resolves to the earlier of its two instants. A nonexistent one is a
/// [`RequestError::NonexistentLocalTime`].
pub fn resolve_specific_time(
    _target: NaiveTime,
    _now: DateTime<Local>,
) -> Result<Delay, RequestError> {
    unimplemented!()
}

/// `HH:MM:SS`. Hours are not clamped to 24: a target one second in the past
/// resolves to exactly 24 hours away, which renders as `24:00:00`.
pub fn format_hms(_seconds: u32) -> String {
    unimplemented!()
}
