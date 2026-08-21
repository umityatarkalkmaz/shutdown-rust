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
pub fn plan_schedule<Tz: TimeZone>(_platform: Platform, _delay: Delay, _now: DateTime<Tz>) -> Plan {
    unimplemented!()
}

/// The command that powers the machine off immediately.
pub fn plan_immediate(_platform: Platform) -> Vec<String> {
    unimplemented!()
}

/// The second route to an immediate shutdown, where the platform has one.
///
/// Only macOS does: when `shutdown -h now` is refused, AppleScript can ask the
/// logged-in session to shut down instead, which does not need the privilege
/// the first command was denied. The original tries this and the port keeps it
/// -- it is the fallback timer's one real chance of working on macOS, and
/// dropping it would quietly remove the only thing that made that path more
/// than a wait followed by an error.
pub fn plan_immediate_fallback(_platform: Platform) -> Option<Vec<String>> {
    unimplemented!()
}

/// The command that calls off a pending shutdown. macOS has none: there the
/// pending shutdown is a child process, cancelled by terminating it, so this
/// returns `None` for [`Platform::MacOs`].
pub fn plan_cancel(_platform: Platform) -> Option<Vec<String>> {
    unimplemented!()
}

/// How a scheduling or cancelling attempt failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// The operating system refused for lack of privilege. On Windows this is
    /// exit code 5 and is reliable; on Unix it is a guess made from stderr
    /// text, so nothing may branch on it -- see [`classify`].
    NotPermitted,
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

/// Decides between [`ErrorKind::NotPermitted`] and [`ErrorKind::CommandFailed`]
/// for a command that ran and failed.
///
/// Windows gives a real answer: exit code 5 is `ERROR_ACCESS_DENIED`. Unix does
/// not, so this matches known stderr text, which is locale-sensitive and will
/// come back wrong on a machine that is not running in English. That is
/// tolerable only because the result changes what the user is told and never
/// what the program does; see docs/SPEC.md section 8.
///
/// Pure, so the heuristic is testable against recorded stderr on any platform
/// without provoking a real permission failure.
pub fn classify(_platform: Platform, _status: Option<i32>, _stderr: &str) -> ErrorKind {
    unimplemented!()
}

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

    // SCAFFOLD: delete this `allow` in the implementation round; `exec.rs`
    // reads the child as soon as cancelling is real.
    #[allow(dead_code)]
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
