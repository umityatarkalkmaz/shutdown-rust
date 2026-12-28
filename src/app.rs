//! The application's state machine, kept separate from anything egui draws.
//!
//! Every transition is a method taking `now` as a parameter and a backend that
//! tests can substitute, so the interesting behaviour -- what happens when
//! cancelling fails, what happens when the fallback timer fires, what happens
//! when the deadline passes and the machine is still running -- is reachable
//! without a display, a real clock or a real `shutdown`.

use chrono::{DateTime, Duration, Local, NaiveTime};

use crate::backend::{Armed, CommandError, ErrorKind, Plan, Platform, ShutdownBackend};
use crate::schedule::{Delay, RequestError, format_hms, resolve_duration, resolve_specific_time};
use crate::{backend, theme};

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
    #[must_use]
    pub fn is_rounded(&self) -> bool {
        self.plan.effective_at != self.plan.requested_at
    }
}

/// What closing the window should do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseAction {
    /// Nothing is armed; just close.
    Close,
    /// Something is armed and the message says what closing does to it. A
    /// shutdown the operating system holds will happen anyway, so the message
    /// names how to call it off from a terminal, with the real process id on
    /// the platform where that is what cancelling means. The in-app timer ends
    /// with the window, so nothing will happen.
    Confirm { message: String },
}

/// Status line shown while nothing is armed. A plain `&'static str` field
/// rather than folded into [`Status::Idle`] itself, because [`Status`]'s
/// shape is fixed by the tests and carries no room for it: idle normally
/// reads "Ready to schedule", but after the 120-second grace period in
/// section 12 elapses it reads "Shutdown did not occur." instead, and that
/// distinction has to live somewhere.
const READY_MESSAGE: &str = "Ready to schedule";
const SHUTDOWN_DID_NOT_OCCUR_MESSAGE: &str = "Shutdown did not occur.";
const ALREADY_SCHEDULED_MESSAGE: &str = "Another shutdown is already scheduled. Cancel it first.";

/// How long after its deadline a shutdown may still be on its way.
///
/// Past this, the operating system's shutdown plainly did not happen, and the
/// in-app timer must not start one: the usual reason for being this late is
/// that the machine was asleep, and powering it off right after the user woke
/// it is not what they asked for hours ago.
const GRACE_SECONDS: i64 = 120;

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
    idle_message: &'static str,
    /// The operating system holds a shutdown this timer did not set, usually
    /// one set before the window was closed and reopened. Its deadline is
    /// unknown, so there is nothing to count down, but it can be called off.
    has_foreign_shutdown: bool,
}

impl<B: ShutdownBackend> Timer<B> {
    /// # Panics
    ///
    /// Never in practice: it builds `target`'s initial value from
    /// `NaiveTime::from_hms_opt(0, 0, 0)`, and midnight is always a valid
    /// time of day.
    pub fn new(backend: B) -> Self {
        Timer {
            backend,
            mode: Mode::default(),
            hours: 0,
            minutes: 0,
            seconds: 0,
            target: NaiveTime::from_hms_opt(0, 0, 0).expect("midnight is always valid"),
            status: Status::Idle,
            error: None,
            idle_message: READY_MESSAGE,
            has_foreign_shutdown: false,
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    /// Duration inputs. Rejects values the spinners themselves are not allowed
    /// to reach, so no combination can express a request the core would refuse
    /// -- the gap that lets the original ask for 99 hours and then report the
    /// refusal as a missing password.
    pub fn set_duration(&mut self, hours: u32, minutes: u32, seconds: u32) {
        let hours = hours.min(24);
        let minutes = minutes.min(59);
        let seconds = seconds.min(59);
        let total = u64::from(hours) * 3600 + u64::from(minutes) * 60 + u64::from(seconds);

        if total > u64::from(crate::schedule::MAX_DELAY_SECONDS) {
            // The only way to overshoot after the per-field clamp above is
            // hours already at its own maximum with a nonzero minutes or
            // seconds tail; clamp the whole request down to the limit rather
            // than accepting a value the core would reject outright.
            self.hours = 24;
            self.minutes = 0;
            self.seconds = 0;
        } else {
            self.hours = hours;
            self.minutes = minutes;
            self.seconds = seconds;
        }
    }

    pub fn duration(&self) -> (u32, u32, u32) {
        (self.hours, self.minutes, self.seconds)
    }

    /// The 15m / 30m / 1h buttons.
    ///
    /// Normalised into hours and minutes rather than stored as a raw minute
    /// count, and routed through `set_duration` so these fields have exactly
    /// one writer. Storing 60 in `minutes` looks equivalent and is not: the
    /// minutes spinner is capped at 59, so the next frame read 60 back, clamped
    /// it, and wrote 59 in -- the 1h button quietly scheduling 59 minutes with
    /// nothing anywhere reporting a change.
    pub fn apply_preset(&mut self, minutes: u32) {
        self.set_duration(minutes / 60, minutes % 60, 0);
    }

    pub fn set_target(&mut self, target: NaiveTime) {
        self.target = target;
    }

    pub fn target(&self) -> NaiveTime {
        self.target
    }

    /// Works out what would be scheduled, without scheduling it. Fails before
    /// any command is built when the request itself is impossible.
    ///
    /// # Errors
    ///
    /// Returns [`RequestError::NotInFuture`] when the requested delay is zero
    /// (duration mode) or the target time has already passed with no later
    /// occurrence (specific-time mode), [`RequestError::TooLong`] when the
    /// delay exceeds [`crate::schedule::MAX_DELAY_SECONDS`], and
    /// [`RequestError::NonexistentLocalTime`] when the target time falls
    /// inside a spring-forward gap.
    pub fn prepare(&self, now: DateTime<Local>) -> Result<Pending, RequestError> {
        let delay = match self.mode {
            Mode::Duration => resolve_duration(self.hours, self.minutes, self.seconds)?,
            Mode::SpecificTime => resolve_specific_time(self.target, now)?,
        };
        let plan = backend::plan_schedule(self.backend.platform(), delay, &now);
        Ok(Pending { plan, delay })
    }

    /// Rebuilds `pending` for the moment the user actually confirms it.
    ///
    /// Commands on Windows and Linux count from when they run, not from when
    /// the dialog opened. The time shown in the dialog is what the user agreed
    /// to, so that instant stays and the delay shrinks.
    ///
    /// # Errors
    ///
    /// Returns [`RequestError::NotInFuture`] when the time shown has passed
    /// while the dialog was open.
    pub fn refresh(
        &self,
        pending: &Pending,
        now: DateTime<Local>,
    ) -> Result<Pending, RequestError> {
        let left = pending.plan.requested_at.with_timezone(&Local) - now;
        // Rounded up, never down: see docs/SPEC.md section 6.
        let seconds = (left + Duration::milliseconds(999)).num_seconds();
        let delay = Delay::new(u64::try_from(seconds).unwrap_or(0))?;
        let plan = backend::plan_schedule(self.backend.platform(), delay, &now);
        Ok(Pending { plan, delay })
    }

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
    pub fn confirm(&mut self, pending: &Pending, now: DateTime<Local>) {
        match self.backend.schedule(&pending.plan) {
            Ok(armed) => {
                log::info!(
                    "Shutdown scheduled: platform={:?} requested_at={} effective_at={} argv={:?}",
                    self.backend.platform(),
                    pending.plan.requested_at,
                    pending.plan.effective_at,
                    pending.plan.argv
                );
                self.error = None;
                self.idle_message = READY_MESSAGE;
                self.has_foreign_shutdown = false;
                self.status = Status::Armed {
                    held: Held::Os,
                    deadline: pending.plan.effective_at.with_timezone(&Local),
                    armed,
                };
            }
            Err(err) => self.arm_from_failure(&err, pending.delay, now),
        }
    }

    /// The ways `confirm` can fail: a fallback timer for anything retrying
    /// could plausibly fix, and staying idle for what it cannot -- there being
    /// no `shutdown` program at all, or the machine already being due to shut
    /// down at some other time.
    fn arm_from_failure(&mut self, err: &CommandError, delay: Delay, now: DateTime<Local>) {
        log::error!(
            "Scheduling failed: kind={:?} status={:?} stderr={}",
            err.kind,
            err.status,
            err.stderr
        );
        let message = err.to_string();
        self.has_foreign_shutdown = err.kind == ErrorKind::AlreadyScheduled;

        match err.kind {
            ErrorKind::AlreadyScheduled => {
                self.error = Some(message);
                self.idle_message = ALREADY_SCHEDULED_MESSAGE;
                self.status = Status::Idle;
            }
            ErrorKind::CommandNotFound => {
                self.error = Some(message);
                self.idle_message = READY_MESSAGE;
                self.status = Status::Idle;
            }
            ErrorKind::NotPermitted | ErrorKind::CommandFailed => {
                log::warn!(
                    "Fallback timer started: kind={:?} message={message}",
                    err.kind
                );
                self.error = Some(message.clone());
                self.status = Status::Armed {
                    held: Held::Fallback {
                        kind: err.kind,
                        message,
                    },
                    deadline: now + Duration::seconds(i64::from(delay.seconds())),
                    armed: Armed::os_held(),
                };
            }
        }
    }

    /// Calls off a pending shutdown.
    ///
    /// Returns to [`Status::Idle`] **only** when the shutdown was really called
    /// off. A failed cancel leaves the countdown running and reports that the
    /// machine is still going down, because it is. On the fallback path there
    /// is nothing scheduled with the operating system, so no command runs and
    /// cancelling cannot fail.
    ///
    /// # Errors
    ///
    /// Returns the backend's [`CommandError`] when the state is
    /// [`Held::Os`] and the platform's cancel command fails; the countdown is
    /// left running in that case. The [`Held::Fallback`] path never fails,
    /// since nothing was scheduled with the operating system to cancel.
    pub fn cancel(&mut self, _now: DateTime<Local>) -> Result<(), CommandError> {
        match std::mem::replace(&mut self.status, Status::Idle) {
            Status::Armed {
                held: Held::Fallback { .. },
                ..
            } => {
                // Nothing was ever scheduled with the operating system, so
                // there is nothing to cancel -- see SPEC.md section 9.
                // Running the platform cancel command here would fail
                // correctly, and then the "only leave armed on success" rule
                // would lock the user into a countdown they cannot stop.
                self.error = None;
                self.idle_message = READY_MESSAGE;
                Ok(())
            }
            Status::Armed {
                held: Held::Os,
                deadline,
                armed,
            } => match self.backend.cancel(armed) {
                Ok(()) => {
                    log::info!("Cancellation succeeded");
                    self.error = None;
                    self.idle_message = READY_MESSAGE;
                    Ok(())
                }
                Err(err) => {
                    log::error!(
                        "Cancellation failed: kind={:?} status={:?} stderr={} -- machine remains scheduled to shut down",
                        err.kind,
                        err.status,
                        err.stderr
                    );
                    self.error = Some(format!("{err} -- machine remains scheduled to shut down"));
                    // The backend consumed the handle it was given regardless
                    // of outcome, so there is nothing left to hold on to but a
                    // placeholder; the deadline and countdown are unaffected.
                    self.status = Status::Armed {
                        held: Held::Os,
                        deadline,
                        armed: Armed::os_held(),
                    };
                    Err(err)
                }
            },
            Status::Idle if self.has_foreign_shutdown => self.cancel_foreign_shutdown(),
            other => {
                // Idle or Firing: the cancel button is disabled in both, so
                // this should be unreachable from the UI, but must not panic
                // if it is somehow called anyway.
                self.status = other;
                Ok(())
            }
        }
    }

    /// Calls off the shutdown that made the operating system refuse ours. On
    /// failure the warning stays, and so does the chance to try again.
    fn cancel_foreign_shutdown(&mut self) -> Result<(), CommandError> {
        match self.backend.cancel(Armed::os_held()) {
            Ok(()) => {
                log::info!("Cancellation succeeded");
                self.error = None;
                self.idle_message = READY_MESSAGE;
                self.has_foreign_shutdown = false;
                Ok(())
            }
            Err(err) => {
                log::error!(
                    "Cancellation failed: kind={:?} status={:?} stderr={}",
                    err.kind,
                    err.status,
                    err.stderr
                );
                self.error = Some(err.to_string());
                Err(err)
            }
        }
    }

    /// Advances the state machine. Called once per frame with the current time;
    /// holds no accumulated count of its own, so a late frame or a suspended
    /// machine cannot make the countdown drift.
    pub fn tick(&mut self, now: DateTime<Local>) {
        // Looping lets one large jump in `now` (a suspend/resume cycle, or a
        // test standing in for one) walk straight through Armed -> Firing ->
        // Idle, instead of needing a separate `tick` call for each state the
        // jump already passed.
        loop {
            match std::mem::replace(&mut self.status, Status::Idle) {
                Status::Armed {
                    held,
                    deadline,
                    armed,
                } => {
                    if now < deadline {
                        self.status = Status::Armed {
                            held,
                            deadline,
                            armed,
                        };
                        return;
                    }
                    let error = match &held {
                        Held::Os => None,
                        Held::Fallback { .. } if (now - deadline).num_seconds() > GRACE_SECONDS => {
                            log::warn!("Fallback shutdown skipped: deadline {deadline} missed");
                            Some(format!(
                                "The time set for the in-app timer ({}) passed while the timer \
                                 could not run, so the shutdown was skipped.",
                                deadline.format("%H:%M:%S")
                            ))
                        }
                        Held::Fallback { .. } => match self.backend.immediate() {
                            Ok(()) => None,
                            Err(err) => {
                                log::error!(
                                    "Fallback shutdown failed: kind={:?} status={:?} stderr={}",
                                    err.kind,
                                    err.status,
                                    err.stderr
                                );
                                Some(err.to_string())
                            }
                        },
                    };
                    self.status = Status::Firing {
                        held,
                        deadline,
                        error,
                    };
                    // Loop again: this same `now` might already be past the
                    // Firing grace period too.
                }
                Status::Firing {
                    held,
                    deadline,
                    error,
                } => {
                    let elapsed_seconds = (now - deadline).num_seconds();
                    if elapsed_seconds > GRACE_SECONDS {
                        log::error!(
                            "Shutdown did not occur: {elapsed_seconds}s elapsed since effective_at"
                        );
                        self.error = error;
                        self.idle_message = SHUTDOWN_DID_NOT_OCCUR_MESSAGE;
                    } else {
                        self.status = Status::Firing {
                            held,
                            deadline,
                            error,
                        };
                    }
                    return;
                }
                Status::Idle => {
                    self.status = Status::Idle;
                    return;
                }
            }
        }
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    /// `HH:MM:SS` remaining, or `--:--:--` when nothing is armed. Never
    /// negative: past the deadline it reads `00:00:00`.
    pub fn countdown_text(&self, now: DateTime<Local>) -> String {
        match &self.status {
            Status::Idle => "--:--:--".to_string(),
            Status::Armed { deadline, .. } => {
                let remaining = (*deadline - now).num_seconds().max(0);
                // `deadline` is always `now` (at arming time) plus a `Delay`,
                // which cannot exceed `MAX_DELAY_SECONDS` (86,400) plus at
                // most 60s of platform rounding, and `now` here only advances
                // forward -- so `remaining` is bounded well within `u32`, and
                // `.max(0)` above already rules out sign loss. Display-only.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let remaining = remaining as u32;
                format_hms(remaining)
            }
            Status::Firing { .. } => format_hms(0),
        }
    }

    pub fn countdown_color(&self) -> egui::Color32 {
        match &self.status {
            Status::Idle => theme::IDLE,
            Status::Armed { held, .. } | Status::Firing { held, .. } => match held {
                Held::Os => theme::OS_ARMED,
                Held::Fallback { .. } => theme::FALLBACK,
            },
        }
    }

    pub fn status_line(&self) -> &str {
        match &self.status {
            Status::Idle => self.idle_message,
            Status::Armed { held: Held::Os, .. } => "System Shutdown Scheduled",
            Status::Armed {
                held: Held::Fallback { .. },
                ..
            } => "OS refused — in-app timer. Keep this window open; the shutdown may fail again.",
            Status::Firing { .. } => "Shutting down...",
        }
    }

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
    pub fn can_cancel(&self) -> bool {
        match self.status {
            Status::Armed { .. } => true,
            Status::Idle => self.has_foreign_shutdown,
            Status::Firing { .. } => false,
        }
    }

    pub fn close_action(&self) -> CloseAction {
        match &self.status {
            Status::Idle | Status::Firing { .. } => CloseAction::Close,
            Status::Armed {
                held: Held::Fallback { .. },
                ..
            } => CloseAction::Confirm {
                message: "The in-app timer stops when this window closes, and the computer will \
                          not shut down. Close this window?"
                    .to_string(),
            },
            Status::Armed { armed, .. } => {
                let message = match (self.backend.platform(), armed.pid()) {
                    (Platform::MacOs, Some(pid)) => format!(
                        "The system shutdown is scheduled and will proceed. Close this window? \
                         You can cancel it from a terminal with `kill {pid}`."
                    ),
                    _ => "The system shutdown is scheduled and will proceed. Close this window? \
                          You can cancel the shutdown from a terminal with `shutdown /a` (Windows) \
                          or `shutdown -c` (Linux)."
                        .to_string(),
                };
                CloseAction::Confirm { message }
            }
        }
    }
}
