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
    // SCAFFOLD: this `allow` exists only because every method body is still
    // `unimplemented!()`, so nothing reads the field yet. Delete it in the
    // implementation round -- it must not outlive the placeholders.
    #[allow(dead_code)]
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
    pub fn new(_backend: B) -> Self {
        unimplemented!()
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn set_mode(&mut self, _mode: Mode) {
        unimplemented!()
    }

    /// Duration inputs. Rejects values the spinners themselves are not allowed
    /// to reach, so no combination can express a request the core would refuse
    /// -- the gap that lets the original ask for 99 hours and then report the
    /// refusal as a missing password.
    pub fn set_duration(&mut self, _hours: u32, _minutes: u32, _seconds: u32) {
        unimplemented!()
    }

    pub fn duration(&self) -> (u32, u32, u32) {
        (self.hours, self.minutes, self.seconds)
    }

    /// The 15m / 30m / 1h buttons.
    pub fn apply_preset(&mut self, _minutes: u32) {
        unimplemented!()
    }

    pub fn set_target(&mut self, _target: NaiveTime) {
        unimplemented!()
    }

    pub fn target(&self) -> NaiveTime {
        self.target
    }

    /// Works out what would be scheduled, without scheduling it. Fails before
    /// any command is built when the request itself is impossible.
    pub fn prepare(&self, _now: DateTime<Local>) -> Result<Pending, RequestError> {
        unimplemented!()
    }

    /// Arms the shutdown the user confirmed.
    ///
    /// On success the state becomes [`Status::Armed`] with [`Held::Os`]. When
    /// the command fails in a way that retrying could fix, the state still
    /// becomes armed but with [`Held::Fallback`] carrying the real error; when
    /// there is nothing to retry -- no `shutdown` program at all -- it stays
    /// idle and reports.
    ///
    /// The original makes no such distinction: whatever went wrong, it starts
    /// its in-app timer for the delay the user asked for and tells them it is
    /// probably a missing password. The fallback deadline here is likewise the
    /// user's own delay -- the difference is which failures earn one.
    pub fn confirm(&mut self, _pending: Pending, _now: DateTime<Local>) {
        unimplemented!()
    }

    /// Calls off a pending shutdown.
    ///
    /// Returns to [`Status::Idle`] **only** when the shutdown was really called
    /// off. A failed cancel leaves the countdown running and reports that the
    /// machine is still going down, because it is. On the fallback path there
    /// is nothing scheduled with the operating system, so no command runs and
    /// cancelling cannot fail.
    pub fn cancel(&mut self, _now: DateTime<Local>) -> Result<(), CommandError> {
        unimplemented!()
    }

    /// Advances the state machine. Called once per frame with the current time;
    /// holds no accumulated count of its own, so a late frame or a suspended
    /// machine cannot make the countdown drift.
    pub fn tick(&mut self, _now: DateTime<Local>) {
        unimplemented!()
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    /// `HH:MM:SS` remaining, or `--:--:--` when nothing is armed. Never
    /// negative: past the deadline it reads `00:00:00`.
    pub fn countdown_text(&self, _now: DateTime<Local>) -> String {
        unimplemented!()
    }

    pub fn countdown_color(&self) -> egui::Color32 {
        unimplemented!()
    }

    pub fn status_line(&self) -> &str {
        unimplemented!()
    }

    /// The error shown beneath the status line, if any.
    pub fn error_line(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// True while the tabs and the schedule button must be disabled.
    pub fn is_locked(&self) -> bool {
        !matches!(self.status, Status::Idle)
    }

    pub fn close_action(&self) -> CloseAction {
        unimplemented!()
    }
}
