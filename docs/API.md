# Public API

Generated from `src/` with every function body removed. This is the surface the
tests are written against. It was first written before any body existed, so that
the tests could be authored against the API rather than against an
implementation; it is kept in step with the API as the crate changes.

## `src/lib.rs`

```rust
//! A shutdown timer for Windows, Linux and macOS.
//!
//! The crate is split so that the parts worth testing can be tested. Deciding
//! *what* command to run is pure ([`backend::plan_schedule`] and friends) and
//! takes the platform as an argument, so every platform's commands are checked
//! from every platform. Running it is behind [`backend::ShutdownBackend`], so
//! the application's state machine can be driven end to end without a single
//! machine powering off.

pub mod app;
pub mod backend;
pub mod schedule;
pub mod theme;

/// Printed by `--version`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
```

## `src/schedule.rs`

```rust
//! Time arithmetic. Pure: nothing here reads a clock, spawns a process or
//! touches the operating system -- `now` is always a parameter. That is what
//! makes the DST rules in docs/SPEC.md section 5 testable at all, since the
//! machine running the tests is almost never in a time zone that is mid
//! transition.

use chrono::{DateTime, NaiveTime, TimeZone};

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
    pub fn new(_seconds: u64) -> Result<Self, RequestError> ;

    pub fn seconds(self) -> u32 {
        self.0
    }
}

/// Duration mode: hours, minutes and seconds as entered.
pub fn resolve_duration(_hours: u32, _minutes: u32, _seconds: u32) -> Result<Delay, RequestError> ;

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
    _target: NaiveTime,
    _now: DateTime<Tz>,
) -> Result<Delay, RequestError> ;

/// `HH:MM:SS`. Hours are not clamped to 24: a target one second in the past
/// resolves to exactly 24 hours away, which renders as `24:00:00`.
pub fn format_hms(_seconds: u32) -> String ;
```

## `src/backend.rs`

```rust
//! Talking to the operating system, split in two halves.
//!
//! The pure half decides *what* to run: [`plan_schedule`], [`plan_immediate`],
//! [`plan_cancel`] and [`classify`] are functions of their arguments and
//! nothing else. They take the platform as a parameter rather than reading
//! `cfg!`, so the Linux test runner checks the Windows and macOS commands too
//! -- the platforms this machine cannot execute are exactly the ones whose
//! behaviour is hardest to get right.
//!
//! The impure half ([`ShutdownBackend`]) runs it. Tests substitute a recorder
//! for the real implementation, so no test ever shuts down a machine.

use chrono::{DateTime, FixedOffset, TimeZone};

use crate::schedule::Delay;

mod exec;
pub use exec::SystemBackend;

/// Which operating system's commands to build. A parameter, never an ambient
/// fact, so every platform's commands are reachable from every platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Platform {
    Windows,
    Linux,
    MacOs,
}

impl Platform {
    /// The platform this binary was compiled for.
    ///
    /// A target that is none of the three fails to build rather than reaching
    /// a runtime branch that quietly does nothing, which is what the Python
    /// original does on an unrecognised platform.
    pub const HOST: Platform = {
        #[cfg(target_os = "windows")]
        {
            Platform::Windows
        }
        #[cfg(target_os = "linux")]
        {
            Platform::Linux
        }
        #[cfg(target_os = "macos")]
        {
            Platform::MacOs
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
        {
            compile_error!(
                "shutdown-timer supports Windows, Linux and macOS only; there is no fallback \
                 that could shut this target down, and a build that silently does nothing is \
                 worse than no build"
            )
        }
    };
}

/// A command to run, together with when the operating system will actually act
/// on it.
///
/// `effective_at` is the point of this type. Linux takes whole minutes and
/// macOS takes a whole minute of the day, so on those platforms the instant the
/// user asked for and the instant the machine powers off are not the same. The
/// countdown follows `effective_at`; see docs/SPEC.md section 6.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Program name first, so a log line records the whole command.
    pub argv: Vec<String>,
    /// Instants rather than zoned times: both are fixed points, and pinning
    /// the offset keeps [`Plan`] comparable in a test without dragging the
    /// caller's zone into the type.
    pub requested_at: DateTime<FixedOffset>,
    pub effective_at: DateTime<FixedOffset>,
}

/// Builds the scheduling command for `platform`.
///
/// Rounding differs by platform because the two Unix platforms round different
/// quantities: Linux rounds the *duration* up to whole minutes (`-h +N` fires N
/// minutes from now), macOS rounds the *deadline* up to the next whole minute
/// (`-h HH:MM` names an absolute minute). Neither ever rounds down; rounding
/// down can put the deadline in the past, which is how the original turns a
/// thirty-second timer into a twenty-four-hour one.
///
/// The zone comes in with `now` and is used, not assumed: macOS names an
/// absolute wall-clock minute, so a DST transition falling between now and the
/// deadline changes which `HH:MM` is correct.
pub fn plan_schedule<Tz: TimeZone>(_platform: Platform, _delay: Delay, _now: DateTime<Tz>) -> Plan ;

/// The command that powers the machine off immediately.
///
/// Windows closes programs by force on its own when the time-out is above
/// zero, so [`plan_schedule`] needs no `/f`. At zero it does not, and a program
/// with unsaved work could block the shutdown, so `/f` is given here.
pub fn plan_immediate(_platform: Platform) -> Vec<String> ;

/// The second route to an immediate shutdown, where the platform has one.
///
/// Only macOS does: when `shutdown -h now` is refused, AppleScript can ask the
/// logged-in session to shut down instead, which does not need the privilege
/// the first command was denied. The original tries this and the port keeps it
/// -- it is the fallback timer's one real chance of working on macOS, and
/// dropping it would quietly remove the only thing that made that path more
/// than a wait followed by an error.
pub fn plan_immediate_fallback(_platform: Platform) -> Option<Vec<String>> ;

/// The command that calls off a pending shutdown. macOS has none: there the
/// pending shutdown is a child process, cancelled by terminating it, so this
/// returns `None` for [`Platform::MacOs`].
pub fn plan_cancel(_platform: Platform) -> Option<Vec<String>> ;

/// How a scheduling or cancelling attempt failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// The operating system refused for lack of privilege. On Windows this is
    /// exit code 5 and is reliable; on Unix it is a guess made from stderr
    /// text, so nothing may branch on it -- see [`classify`].
    NotPermitted,
    /// Windows already holds a scheduled shutdown and takes no second one. It
    /// has an exit code of its own, so this is reliable. Only Windows reports
    /// it: on Linux a new schedule replaces the earlier one.
    AlreadyScheduled,
    /// No `shutdown` program exists. Comes from the spawn failing, so it is
    /// reliable everywhere.
    CommandNotFound,
    /// The command ran and failed for some other reason.
    CommandFailed,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{}: {stderr}", argv.join(" "))]
pub struct CommandError {
    pub kind: ErrorKind,
    pub argv: Vec<String>,
    pub status: Option<i32>,
    pub stderr: String,
}

/// Tells [`ErrorKind::NotPermitted`], [`ErrorKind::AlreadyScheduled`] and
/// [`ErrorKind::CommandFailed`] apart for a command that ran and failed.
///
/// Windows gives real answers: exit code 5 is `ERROR_ACCESS_DENIED` and 1190 is
/// `ERROR_SHUTDOWN_IS_SCHEDULED`. Unix does not, so this matches known stderr text, which is locale-sensitive and will
/// come back wrong on a machine that is not running in English. That is
/// tolerable only because the result changes what the user is told and never
/// what the program does; see docs/SPEC.md section 8.
///
/// Pure, so the heuristic is testable against recorded stderr on any platform
/// without provoking a real permission failure.
pub fn classify(_platform: Platform, _status: Option<i32>, _stderr: &str) -> ErrorKind ;

/// What the caller must hold on to while a shutdown is pending.
///
/// On Windows and Linux the operating system owns the timer and there is
/// nothing to keep, but on macOS the pending shutdown *is* a live child
/// process: cancelling means terminating that specific child, not signalling
/// every process on the machine called `shutdown` as the original does.
///
/// Both constructors are public because a test's fake backend has to return
/// one, and a fake that cannot be built is a state machine that cannot be
/// tested.
#[derive(Debug)]
pub struct Armed(Option<std::process::Child>);

impl Armed {
    /// The operating system holds the deadline; there is nothing to keep.
    pub fn os_held() -> Self {
        Armed(None)
    }

    /// A live child process holds the deadline and cancelling means killing it.
    pub fn holding(child: std::process::Child) -> Self {
        Armed(Some(child))
    }

    /// The process id of the pending shutdown, where one exists. Used to tell
    /// a macOS user how to call the shutdown off after closing the window,
    /// with the actual number rather than instructions to go looking for it.
    pub fn pid(&self) -> Option<u32> {
        self.0.as_ref().map(std::process::Child::id)
    }

    pub(crate) fn into_child(self) -> Option<std::process::Child> {
        self.0
    }
}

/// The impure half: runs the commands the pure half builds.
///
/// A trait so the application's state machine can be driven by a recorder in
/// tests. Implementations must not build their own commands; everything they
/// run arrives as a [`Plan`] or an argv.
pub trait ShutdownBackend {
    fn platform(&self) -> Platform;

    fn schedule(&mut self, plan: &Plan) -> Result<Armed, CommandError>;

    /// Calls off the shutdown `armed` represents. Consumes it: a cancelled
    /// shutdown cannot be cancelled twice, and on macOS the child it holds has
    /// been reaped.
    fn cancel(&mut self, armed: Armed) -> Result<(), CommandError>;

    /// Powers the machine off now. Used when the in-app fallback timer reaches
    /// zero -- the one moment where the fallback either works or does not.
    ///
    /// Where [`plan_immediate_fallback`] offers a second route, it is tried
    /// after the first fails. The error reported is the *first* command's:
    /// that is the one that says why the machine is still running. A failure of
    /// the second route is reported too, never swallowed, but it does not
    /// replace the first.
    fn immediate(&mut self) -> Result<(), CommandError>;
}
```

## `src/backend/exec.rs`

```rust
//! The real backend: runs the argv the pure half produced.

use super::{Armed, CommandError, Plan, Platform, ShutdownBackend};

/// Runs commands against the host operating system.
#[derive(Debug, Default)]
pub struct SystemBackend;

impl ShutdownBackend for SystemBackend {
    fn platform(&self) -> Platform {
        Platform::HOST
    }

    fn schedule(&mut self, _plan: &Plan) -> Result<Armed, CommandError> ;

    fn cancel(&mut self, _armed: Armed) -> Result<(), CommandError> ;

    fn immediate(&mut self) -> Result<(), CommandError> ;
}
```

## `src/app.rs`

```rust
//! The application's state machine, kept separate from anything egui draws.
//!
//! Every transition is a method taking `now` as a parameter and a backend that
//! tests can substitute, so the interesting behaviour -- what happens when
//! cancelling fails, what happens when the fallback timer fires, what happens
//! when the deadline passes and the machine is still running -- is reachable
//! without a display, a real clock or a real `shutdown`.

use chrono::{DateTime, Local, NaiveTime};

use crate::backend::{Armed, CommandError, ErrorKind, Plan, ShutdownBackend};
use crate::schedule::{Delay, RequestError};

/// Which tab is in front.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Duration,
    SpecificTime,
}

/// How a pending shutdown is being held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Held {
    /// The operating system accepted the schedule and owns the deadline.
    Os,
    /// The operating system refused; only this application's own timer is
    /// counting, and it will try the shutdown itself when it reaches zero.
    /// Carries the refusal so the user is told what actually went wrong rather
    /// than being handed a guess about privileges.
    Fallback { kind: ErrorKind, message: String },
}

/// The three states of docs/SPEC.md section 12.
#[derive(Debug)]
pub enum Status {
    Idle,
    Armed {
        held: Held,
        deadline: DateTime<Local>,
        armed: Armed,
    },
    /// The deadline has passed. On the [`Held::Os`] path this is simply the
    /// machine going down; on the fallback path this is where the shutdown is
    /// attempted, and `error` records it failing.
    Firing {
        held: Held,
        deadline: DateTime<Local>,
        error: Option<String>,
    },
}

/// What the confirmation dialog must show before anything is armed. Produced
/// by [`Timer::prepare`] and consumed by [`Timer::confirm`], so the user
/// confirms the command that will actually run -- including its effective time
/// when that differs from what they typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub plan: Plan,
    pub delay: Delay,
}

impl Pending {
    /// True when the operating system cannot honour the request to the second,
    /// so the dialog must show the effective time as well as the requested one.
    pub fn is_rounded(&self) -> bool {
        self.plan.effective_at != self.plan.requested_at
    }
}

/// What closing the window should do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseAction {
    /// Nothing is armed; just close.
    Close,
    /// A shutdown is pending and will happen whether this window is open or
    /// not. The message names how to call it off from a terminal, with the
    /// real process id on the platform where that is what cancelling means.
    Confirm { message: String },
}

pub struct Timer<B: ShutdownBackend> {
    backend: B,
    mode: Mode,
    hours: u32,
    minutes: u32,
    seconds: u32,
    target: NaiveTime,
    status: Status,
    /// Last thing that went wrong, shown under the status line until something
    /// replaces it. Never cleared silently by a transition that did not fix it.
    error: Option<String>,
}

impl<B: ShutdownBackend> Timer<B> {
    pub fn new(_backend: B) -> Self ;

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn set_mode(&mut self, _mode: Mode) ;

    /// Duration inputs. Rejects values the spinners themselves are not allowed
    /// to reach, so no combination can express a request the core would refuse
    /// -- the gap that lets the original ask for 99 hours and then report the
    /// refusal as a missing password.
    pub fn set_duration(&mut self, _hours: u32, _minutes: u32, _seconds: u32) ;

    pub fn duration(&self) -> (u32, u32, u32) {
        (self.hours, self.minutes, self.seconds)
    }

    /// The 15m / 30m / 1h buttons.
    pub fn apply_preset(&mut self, _minutes: u32) ;

    pub fn set_target(&mut self, _target: NaiveTime) ;

    pub fn target(&self) -> NaiveTime {
        self.target
    }

    /// Works out what would be scheduled, without scheduling it. Fails before
    /// any command is built when the request itself is impossible.
    pub fn prepare(&self, _now: DateTime<Local>) -> Result<Pending, RequestError> ;

    /// Rebuilds `pending` for the moment the user actually confirms it.
    ///
    /// Commands on Windows and Linux count from when they run, not from when
    /// the dialog opened. The time shown in the dialog is what the user agreed
    /// to, so that instant stays and the delay shrinks.
    pub fn refresh(&self, _pending: &Pending, _now: DateTime<Local>) -> Result<Pending, RequestError> ;

    /// Arms the shutdown the user confirmed.
    ///
    /// On success the state becomes [`Status::Armed`] with [`Held::Os`]. When
    /// the command fails in a way that retrying could fix, the state still
    /// becomes armed but with [`Held::Fallback`] carrying the real error; when
    /// there is nothing to retry -- no `shutdown` program at all, or a shutdown
    /// that is already scheduled -- it stays idle and reports.
    ///
    /// The original makes no such distinction: whatever went wrong, it starts
    /// its in-app timer for the delay the user asked for and tells them it is
    /// probably a missing password. The fallback deadline here is likewise the
    /// user's own delay -- the difference is which failures earn one.
    pub fn confirm(&mut self, _pending: &Pending, _now: DateTime<Local>) ;

    /// Calls off a pending shutdown.
    ///
    /// Returns to [`Status::Idle`] **only** when the shutdown was really called
    /// off. A failed cancel leaves the countdown running and reports that the
    /// machine is still going down, because it is. On the fallback path there
    /// is nothing scheduled with the operating system, so no command runs and
    /// cancelling cannot fail.
    pub fn cancel(&mut self, _now: DateTime<Local>) -> Result<(), CommandError> ;

    /// Advances the state machine. Called once per frame with the current time;
    /// holds no accumulated count of its own, so a late frame or a suspended
    /// machine cannot make the countdown drift.
    pub fn tick(&mut self, _now: DateTime<Local>) ;

    pub fn status(&self) -> &Status {
        &self.status
    }

    /// `HH:MM:SS` remaining, or `--:--:--` when nothing is armed. Never
    /// negative: past the deadline it reads `00:00:00`.
    pub fn countdown_text(&self, _now: DateTime<Local>) -> String ;

    pub fn countdown_color(&self) -> egui::Color32 ;

    pub fn status_line(&self) -> &str ;

    /// The error shown beneath the status line, if any.
    pub fn error_line(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// True while the tabs and the schedule button must be disabled.
    pub fn is_locked(&self) -> bool {
        !matches!(self.status, Status::Idle)
    }

    /// True while there is a pending shutdown that [`Timer::cancel`] can call
    /// off: this timer's own, or one the operating system already held.
    pub fn can_cancel(&self) -> bool ;

    pub fn close_action(&self) -> CloseAction ;
}
```

## `src/theme.rs`

```rust
//! Catppuccin Mocha, the palette the Python original uses. Colours the tests
//! assert on live here so a test names the role, not a hex string.

use egui::Color32;

pub const BASE: Color32 = Color32::from_rgb(0x1e, 0x1e, 0x2e);
pub const TEXT: Color32 = Color32::from_rgb(0xcd, 0xd6, 0xf4);
pub const SURFACE: Color32 = Color32::from_rgb(0x31, 0x32, 0x44);
pub const OVERLAY: Color32 = Color32::from_rgb(0x45, 0x47, 0x5a);

/// Countdown while nothing is armed.
pub const IDLE: Color32 = Color32::from_rgb(0x89, 0xb4, 0xfa);
/// Countdown while the operating system holds the deadline.
pub const OS_ARMED: Color32 = Color32::from_rgb(0xf3, 0x8b, 0xa8);
/// Countdown while only the in-app fallback timer holds it.
pub const FALLBACK: Color32 = Color32::from_rgb(0xf9, 0xe2, 0xaf);
```

## `src/ui.rs`

```rust
//! The egui window. Deliberately thin: every decision -- what is armed, what
//! the countdown reads, what closing the window should do -- belongs to
//! `Timer`, which is tested. This layer reads `Timer`'s state and forwards
//! events into it.

/// Where the window reads the current time. Injected rather than called
/// directly so a test can hold the clock still.
pub type Clock = Box<dyn Fn() -> DateTime<Local>>;

/// Opens the real window with the real backend. Never called from a test.
pub fn run() -> eframe::Result;

/// Applies the font and the Catppuccin Mocha palette. Public because the UI
/// tests build the window without going through `run`.
pub fn install_theme(ctx: &egui::Context);

pub struct GuiApp<B: ShutdownBackend> { /* private */ }

impl<B: ShutdownBackend> GuiApp<B> {
    /// The window as it runs for real.
    pub fn new(backend: B) -> Self;
    /// The same window with its clock supplied from outside; this is what the
    /// UI tests build.
    pub fn with_clock(backend: B, clock: Clock) -> Self;
}

impl<B: ShutdownBackend + 'static> eframe::App for GuiApp<B> { .. }
```
