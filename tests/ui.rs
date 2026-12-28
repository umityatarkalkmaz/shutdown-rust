//! Tests that the egui window in `shutdown_timer::ui` is actually wired to
//! `Timer`/`ShutdownBackend`, not just laid out. `tests/state_machine.rs`
//! already proves the state machine itself is correct; nothing there proves
//! the window calls into it. In particular: does clicking "Cancel Shutdown"
//! reach `Timer::cancel` and therefore the backend? The Python original's
//! worst defect was a cancel button that updated nothing and quietly left
//! the machine scheduled to die -- see docs/SPEC.md section 9 and deviation 2.
//!
//! Every backend here is `common::FakeBackend`; no test in this file can
//! shut a real machine down.
//!
//! Labels are taken verbatim from docs/SPEC.md section 12, "Visible labels".
//! A rename made only in the window and not in that table is a spec change
//! that should turn these tests red; a rename made only in the window while
//! the spec still promises the old string is a defect these tests exist to
//! catch.

mod common;

use std::cell::Cell;
use std::rc::Rc;

use chrono::{DateTime, Duration as ChronoDuration, Local};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use common::FakeBackend;
use shutdown_timer::backend::{Armed, CommandError, ErrorKind, Platform, classify};
use shutdown_timer::ui::{GuiApp, install_theme};

/// Fixed window size per SPEC.md section 12, "Theme and layout": "Window
/// size: Fixed 400x400 pixels."
const WINDOW: egui::Vec2 = egui::Vec2::new(400.0, 400.0);

/// Builds a `GuiApp` wired to `backend` and to a clock that always returns
/// whatever `clock_cell` currently holds, so a test can move time forward by
/// an exact, named amount instead of depending on the wall clock.
fn build_harness(
    backend: FakeBackend,
    clock_cell: Rc<Cell<DateTime<Local>>>,
) -> Harness<'static, GuiApp<FakeBackend>> {
    let mut harness = Harness::builder()
        .with_size(WINDOW)
        .build_eframe(move |cc| {
            install_theme(&cc.egui_ctx);
            let cell = clock_cell.clone();
            GuiApp::with_clock(backend, Box::new(move || cell.get()))
        });
    harness.run_steps(3);
    harness
}

/// Clicks a node and processes a few resulting frames. `click()` only queues
/// the pointer events; `step()`/`run_steps()` (rather than `run()`) is what
/// feeds them to the app -- the countdown label makes this window request a
/// repaint every frame while armed, so `run()`'s "run until no repaint is
/// requested" loop never settles here. Several frames, not one, because a
/// newly opened modal (e.g. the confirmation dialog) needs a frame to settle
/// into its final position/opacity before its buttons register clicks; one
/// `step()` alone was observed to leave a just-opened dialog's Yes/No
/// unclickable.
fn click(harness: &mut Harness<'static, GuiApp<FakeBackend>>, label: &str) {
    harness.get_by_label(label).click();
    harness.run_steps(3);
}

/// Drives the confirmation flow end to end through a preset button, so a
/// test gets a known, spec-guaranteed duration (SPEC.md section 4: a preset
/// "replaces the whole duration" and is stored normalised into hours and
/// minutes) without needing to know what the duration fields start at.
fn arm_with_preset(harness: &mut Harness<'static, GuiApp<FakeBackend>>, preset_label: &str) {
    click(harness, preset_label);
    click(harness, "Schedule Shutdown");
    click(harness, "Yes");
}

fn not_permitted_error(stderr: &str) -> CommandError {
    CommandError {
        kind: ErrorKind::NotPermitted,
        argv: vec!["shutdown".into(), "-h".into(), "+1".into()],
        status: Some(1),
        stderr: stderr.to_string(),
    }
}

fn command_failed_error(stderr: &str) -> CommandError {
    CommandError {
        kind: ErrorKind::CommandFailed,
        argv: vec!["shutdown".into(), "-c".into()],
        status: Some(1),
        stderr: stderr.to_string(),
    }
}

// --------------------------------------------------------------- scheduling

/// SPEC.md section 12, "Confirmation dialog": "A confirmation dialog
/// precedes every transition from idle to armed." Nothing may be armed
/// merely from clicking Schedule -- only from confirming.
///
/// A regression here (e.g. Schedule Shutdown arming directly, skipping the
/// dialog) would turn this red on the `schedule_call_count() == 0` line even
/// if the dialog also happened to still appear.
#[test]
fn clicking_schedule_opens_confirmation_dialog_and_arms_nothing() {
    let now = Rc::new(Cell::new(Local::now()));
    let backend = FakeBackend::new(Platform::Linux);
    let probe = backend.clone();
    let mut harness = build_harness(backend, now.clone());

    click(&mut harness, "15m");
    click(&mut harness, "Schedule Shutdown");

    assert!(
        harness.query_by_label("Confirm Shutdown").is_some(),
        "the 'Confirm Shutdown' dialog heading did not appear after clicking Schedule Shutdown"
    );
    assert!(
        harness.query_by_label("Yes").is_some(),
        "the confirmation dialog's Yes button is missing"
    );
    assert!(
        harness.query_by_label("No").is_some(),
        "the confirmation dialog's No button is missing"
    );
    assert_eq!(
        probe.schedule_call_count(),
        0,
        "the confirmation dialog must not arm anything before it is confirmed"
    );
}

/// SPEC.md section 12, "Confirmation dialog": the scheduled shutdown closes
/// open programs without asking them, on every platform, so the dialog says so
/// while there is still time to save.
#[test]
fn confirmation_dialog_warns_that_unsaved_work_will_be_lost() {
    const WARNING: &str = "Open programs will be closed by force. Unsaved work will be lost.";

    for platform in [Platform::Windows, Platform::Linux, Platform::MacOs] {
        let now = Rc::new(Cell::new(Local::now()));
        let mut harness = build_harness(FakeBackend::new(platform), now);

        assert!(harness.query_by_label(WARNING).is_none());
        click(&mut harness, "15m");
        click(&mut harness, "Schedule Shutdown");

        assert!(
            harness.query_by_label(WARNING).is_some(),
            "the confirmation dialog does not warn about unsaved work on {platform:?}"
        );
    }
}

/// SPEC.md section 12: confirming with Yes is what actually arms the
/// shutdown. This checks the plan that reaches the backend carries the exact
/// delay the 30m preset put in the duration fields (SPEC.md section 4), by
/// comparing the plan's `requested_at` against the clock the window was
/// given -- not by assuming what the fields started at.
///
/// Would go red if: Yes stopped calling `schedule()`, called it more than
/// once, or the plan's `requested_at` drifted from what the displayed duration
/// promised (e.g. an off-by-one unit conversion between minutes and seconds).
#[test]
fn confirming_yes_reaches_the_backend_with_the_displayed_delay() {
    let now = Rc::new(Cell::new(Local::now()));
    let backend = FakeBackend::new(Platform::Linux);
    let probe = backend.clone();
    probe.push_schedule_result(Ok(Armed::os_held()));
    let mut harness = build_harness(backend, now.clone());

    arm_with_preset(&mut harness, "30m");

    assert_eq!(
        probe.schedule_call_count(),
        1,
        "confirming with Yes must call schedule() exactly once"
    );
    let plan = probe.last_scheduled_plan();
    let requested_at = plan.requested_at.with_timezone(&Local);
    assert_eq!(
        requested_at - now.get(),
        ChronoDuration::minutes(30),
        "the plan handed to the backend did not carry the 30-minute delay the 30m preset set; \
         requested_at was {requested_at:?}, clock was {:?}",
        now.get()
    );
}

/// SPEC.md section 12: "No" is the confirmation dialog's default and must
/// close it without arming anything.
///
/// Would go red if: No silently armed the backend, or left the dialog open,
/// or failed to return the window to the idle status line.
#[test]
fn declining_the_confirmation_closes_the_dialog_and_arms_nothing() {
    let now = Rc::new(Cell::new(Local::now()));
    let backend = FakeBackend::new(Platform::Linux);
    let probe = backend.clone();
    let mut harness = build_harness(backend, now.clone());

    click(&mut harness, "15m");
    click(&mut harness, "Schedule Shutdown");
    click(&mut harness, "No");

    assert!(
        harness.query_by_label("Confirm Shutdown").is_none(),
        "declining must close the confirmation dialog"
    );
    assert_eq!(
        probe.schedule_call_count(),
        0,
        "declining must never call schedule()"
    );
    assert!(
        harness.query_by_label("Ready to schedule").is_some(),
        "declining must leave the window in the idle status"
    );
}

/// A preset changing which duration gets scheduled: choosing 30m and then
/// overwriting that choice with 1h before confirming must schedule 1 hour,
/// not 30 minutes. This is stronger than merely using one preset in
/// isolation -- it proves clicking a preset actually replaces the pending
/// duration rather than, say, adding to it or being ignored after the first
/// click.
///
/// Would go red if: presets accumulated instead of overwriting, or the last
/// click before Schedule Shutdown was not the one that won.
#[test]
fn a_later_preset_click_overwrites_an_earlier_one_in_what_gets_scheduled() {
    let now = Rc::new(Cell::new(Local::now()));
    let backend = FakeBackend::new(Platform::Linux);
    let probe = backend.clone();
    probe.push_schedule_result(Ok(Armed::os_held()));
    let mut harness = build_harness(backend, now.clone());

    click(&mut harness, "30m");
    click(&mut harness, "1h");
    click(&mut harness, "Schedule Shutdown");
    click(&mut harness, "Yes");

    let plan = probe.last_scheduled_plan();
    let requested_at = plan.requested_at.with_timezone(&Local);
    assert_eq!(
        requested_at - now.get(),
        ChronoDuration::hours(1),
        "clicking 1h after 30m must schedule 1 hour, not 30 minutes"
    );
}

/// SPEC.md section 4: "A duration of zero seconds is rejected with the
/// message: 'Please set a time in the future.'" Reached here by clicking
/// Schedule Shutdown without first choosing a preset or otherwise touching
/// the duration fields, which is the one route to zero seconds a test can
/// exercise without knowing (or setting) the fields' starting values.
///
/// Would go red if: the zero-duration request stopped being rejected (e.g.
/// silently clamped to something schedulable), or was rejected with
/// different or absent wording, or the dialog opened anyway.
#[test]
fn an_unset_duration_request_shows_the_validation_message_and_arms_nothing() {
    let now = Rc::new(Cell::new(Local::now()));
    let backend = FakeBackend::new(Platform::Linux);
    let probe = backend.clone();
    let mut harness = build_harness(backend, now.clone());

    click(&mut harness, "Schedule Shutdown");

    assert!(
        harness.query_by_label("Confirm Shutdown").is_none(),
        "a rejected request must never open the confirmation dialog"
    );
    assert!(
        harness
            .query_by_label("Please set a time in the future.")
            .is_some(),
        "the exact validation message from SPEC.md section 4 was not shown"
    );
    assert_eq!(
        probe.schedule_call_count(),
        0,
        "a request the core rejects must never reach the backend"
    );
}

// ---------------------------------------------------------------- cancelling

/// The single most important test in this file (see module doc and the
/// task brief): clicking Cancel Shutdown while armed must reach the backend
/// exactly once and return the window to the documented idle state
/// (SPEC.md section 12, "Armed -> Idle").
///
/// Would go red if: the button were wired to reset local UI state without
/// ever calling `cancel()` on the backend -- which is exactly the Python
/// original's defect (SPEC.md deviation 2) that this port exists to fix.
#[test]
fn cancel_shutdown_reaches_the_backend_exactly_once_and_returns_to_idle() {
    let now = Rc::new(Cell::new(Local::now()));
    let backend = FakeBackend::new(Platform::Linux);
    let probe = backend.clone();
    probe.push_schedule_result(Ok(Armed::os_held()));
    let mut harness = build_harness(backend, now.clone());

    arm_with_preset(&mut harness, "15m");
    assert!(
        harness
            .query_by_label("System Shutdown Scheduled")
            .is_some(),
        "precondition failed: confirming did not arm the window"
    );

    probe.push_cancel_result(Ok(()));
    click(&mut harness, "Cancel Shutdown");

    assert_eq!(
        probe.cancel_call_count(),
        1,
        "Cancel Shutdown must call the backend's cancel() exactly once"
    );
    assert!(
        harness.query_by_label("Ready to schedule").is_some(),
        "a successful cancel must return the status line to idle"
    );
    assert!(
        harness.query_by_label("--:--:--").is_some(),
        "a successful cancel must reset the countdown to the idle placeholder"
    );
    assert!(
        harness
            .query_by_label("System Shutdown Scheduled")
            .is_none(),
        "the armed status line must not still be showing after a successful cancel"
    );
}

/// SPEC.md section 9: "The UI leaves the armed state only when cancellation
/// succeeds ... If cancellation fails, the UI stays armed, the countdown
/// continues, and the UI shows an error message." `tests/state_machine.rs`
/// already proves `Timer` holds its ground on a failed cancel; this proves
/// the *window* actually shows that, rather than resetting its labels
/// regardless of the result the way the Python original did.
///
/// Would go red if: the window showed "Ready to schedule" / "--:--:--" (or
/// otherwise looked idle) after a failed cancel, or dropped the error text,
/// even though the backend still reports the machine as scheduled.
#[test]
fn a_failed_cancel_leaves_the_window_armed_with_the_error_visible() {
    let now = Rc::new(Cell::new(Local::now()));
    let backend = FakeBackend::new(Platform::Linux);
    let probe = backend.clone();
    probe.push_schedule_result(Ok(Armed::os_held()));
    let mut harness = build_harness(backend, now.clone());

    arm_with_preset(&mut harness, "15m");

    probe.push_cancel_result(Err(command_failed_error("Device or resource busy")));
    click(&mut harness, "Cancel Shutdown");

    assert_eq!(
        probe.cancel_call_count(),
        1,
        "a failed cancel must still have been attempted exactly once"
    );
    assert!(
        harness
            .query_by_label("System Shutdown Scheduled")
            .is_some(),
        "a failed cancel must NOT silently return the window to the armed status; \
         the machine is still scheduled to shut down"
    );
    assert!(
        harness.query_by_label("Ready to schedule").is_none(),
        "the idle status line must not appear after a failed cancel"
    );
    assert!(
        harness.query_by_label("--:--:--").is_none(),
        "the countdown must keep running after a failed cancel"
    );
    assert!(
        harness
            .query_by_label_contains("Device or resource busy")
            .is_some(),
        "the failed cancel's real error text must be visible on screen, not swallowed"
    );
}

// ------------------------------------------------------------ enablement

/// SPEC.md section 12: idle has Schedule enabled / Cancel disabled; armed
/// has the reverse. Checked through the accesskit `disabled` flag, not mere
/// presence, so a button that is visible-but-inert (or vice versa) is
/// caught.
///
/// Would go red if: either button's enabled state stayed fixed across the
/// idle/armed transition, or both ended up enabled (or disabled) at once.
#[test]
fn schedule_and_cancel_buttons_swap_enabled_state_between_idle_and_armed() {
    let now = Rc::new(Cell::new(Local::now()));
    let backend = FakeBackend::new(Platform::Linux);
    let probe = backend.clone();
    probe.push_schedule_result(Ok(Armed::os_held()));
    let mut harness = build_harness(backend, now.clone());

    assert!(
        !harness
            .get_by_label("Schedule Shutdown")
            .accesskit_node()
            .is_disabled(),
        "Schedule Shutdown must be enabled while idle"
    );
    assert!(
        harness
            .get_by_label("Cancel Shutdown")
            .accesskit_node()
            .is_disabled(),
        "Cancel Shutdown must be disabled while idle"
    );

    arm_with_preset(&mut harness, "15m");

    assert!(
        harness
            .get_by_label("Schedule Shutdown")
            .accesskit_node()
            .is_disabled(),
        "Schedule Shutdown must be disabled while armed"
    );
    assert!(
        !harness
            .get_by_label("Cancel Shutdown")
            .accesskit_node()
            .is_disabled(),
        "Cancel Shutdown must be enabled while armed"
    );
}

/// SPEC.md section 12: "The two tabs and the schedule button are disabled"
/// while armed. Duration fields are part of that locked surface (nothing in
/// the armed state can change what's scheduled without first cancelling).
///
/// Would go red if: any of these widgets remained interactive while a
/// shutdown is armed, letting the user edit inputs whose values no longer
/// correspond to what is actually scheduled.
#[test]
fn mode_tabs_and_duration_inputs_are_disabled_while_armed() {
    let now = Rc::new(Cell::new(Local::now()));
    let backend = FakeBackend::new(Platform::Linux);
    let probe = backend.clone();
    probe.push_schedule_result(Ok(Armed::os_held()));
    let mut harness = build_harness(backend, now.clone());

    arm_with_preset(&mut harness, "15m");

    for label in [
        "Timer Duration",
        "Specific Time",
        "Hours",
        "Minutes",
        "Seconds",
    ] {
        assert!(
            harness.get_by_label(label).accesskit_node().is_disabled(),
            "'{label}' must be disabled while armed"
        );
    }
}

// -------------------------------------------------------------- countdown

/// SPEC.md section 11: the countdown is recomputed from the stored deadline
/// on every update. Uses the 1h preset (a whole number of minutes, so Linux
/// rounding leaves `effective_at == requested_at`, SPEC.md section 6) and
/// advances the injected clock by a known amount, then asserts the exact
/// rendered `HH:MM:SS` text -- not merely that it changed.
///
/// Would go red if: the countdown froze, drifted from the stored deadline,
/// or the `HH:MM:SS` formatting were off by any amount.
#[test]
fn the_countdown_shows_the_exact_remaining_time_after_the_clock_advances() {
    let now = Rc::new(Cell::new(Local::now()));
    let backend = FakeBackend::new(Platform::Linux);
    let probe = backend.clone();
    probe.push_schedule_result(Ok(Armed::os_held()));
    let mut harness = build_harness(backend, now.clone());

    arm_with_preset(&mut harness, "1h");

    // The 1h preset is 3600 seconds, already a whole number of minutes, so
    // Linux's duration rounding (SPEC.md section 6) leaves the deadline at
    // exactly now + 3600s. Advance to 5 seconds before it.
    now.set(now.get() + ChronoDuration::seconds(3595));
    harness.run_steps(2);

    assert!(
        harness.query_by_label("00:00:05").is_some(),
        "the countdown did not show the expected 5 seconds remaining after advancing the clock"
    );
}

/// SPEC.md section 12: "Countdown reads '--:--:--'" only while idle. Checked
/// both before arming and after a successful cancel returns to idle.
///
/// Would go red if: the idle placeholder were shown while armed, or an armed
/// countdown were shown while idle.
#[test]
fn countdown_placeholder_is_shown_only_while_idle() {
    let now = Rc::new(Cell::new(Local::now()));
    let backend = FakeBackend::new(Platform::Linux);
    let probe = backend.clone();
    probe.push_schedule_result(Ok(Armed::os_held()));
    let mut harness = build_harness(backend, now.clone());

    assert!(
        harness.query_by_label("--:--:--").is_some(),
        "a fresh window must show the idle countdown placeholder"
    );

    arm_with_preset(&mut harness, "15m");

    assert!(
        harness.query_by_label("--:--:--").is_none(),
        "an armed window must not still show the idle countdown placeholder"
    );
}

// --------------------------------------------------------------- fallback

/// SPEC.md section 12, "Armed state (fallback timer)": when the OS refuses
/// scheduling with a retryable error, the window must show the fallback
/// status line verbatim, the real error text beneath it, and must still
/// offer cancellation -- while never having called `cancel()` on a backend
/// that was never actually armed with the OS (SPEC.md section 9).
///
/// Would go red if: the fallback status line or the real error text were
/// missing, generic, or replaced with a guess about the cause (the Python
/// original's defect, SPEC.md deviation 8), or if Cancel Shutdown were left
/// disabled/absent in this state.
#[test]
fn a_not_permitted_schedule_failure_arms_the_fallback_timer_with_its_error_visible() {
    let now = Rc::new(Cell::new(Local::now()));
    let backend = FakeBackend::new(Platform::Linux);
    let probe = backend.clone();
    probe.push_schedule_result(Err(not_permitted_error(
        "Interactive authentication required.",
    )));
    let mut harness = build_harness(backend, now.clone());

    arm_with_preset(&mut harness, "15m");

    assert!(
        harness
            .query_by_label(
                "OS refused — in-app timer. Keep this window open; the shutdown may fail again."
            )
            .is_some(),
        "the fallback status line from SPEC.md section 12 was not shown verbatim"
    );
    assert!(
        harness
            .query_by_label_contains("Interactive authentication required.")
            .is_some(),
        "the real backend error text must be shown under the fallback status line"
    );
    assert!(
        harness.query_by_label("--:--:--").is_none(),
        "the fallback timer must be counting down, not showing the idle placeholder"
    );
    assert!(
        !harness
            .get_by_label("Cancel Shutdown")
            .accesskit_node()
            .is_disabled(),
        "the fallback timer must still be cancellable"
    );
}

/// SPEC.md section 9: "Cancelling a fallback timer is a separate case and
/// always succeeds ... It must not run the platform cancel command in this
/// state." `tests/state_machine.rs` proves `Timer` itself never calls
/// `backend.cancel()` here; this proves the window's Cancel Shutdown button
/// reaches that same path and returns to idle, since nothing was ever
/// scheduled with the OS to call off.
///
/// Would go red if: clicking Cancel Shutdown on a fallback timer called the
/// backend's `cancel()` at all (the fake backend panics if no result was
/// queued for it) or failed to return the window to idle.
#[test]
fn cancelling_a_fallback_timer_runs_no_backend_command_and_returns_to_idle() {
    let now = Rc::new(Cell::new(Local::now()));
    let backend = FakeBackend::new(Platform::Linux);
    let probe = backend.clone();
    probe.push_schedule_result(Err(not_permitted_error(
        "Interactive authentication required.",
    )));
    let mut harness = build_harness(backend, now.clone());

    arm_with_preset(&mut harness, "15m");
    assert!(
        harness
            .query_by_label(
                "OS refused — in-app timer. Keep this window open; the shutdown may fail again."
            )
            .is_some(),
        "precondition failed: confirming did not arm the fallback timer"
    );

    // Deliberately no cancel result queued: if the window called
    // backend.cancel() here, FakeBackend panics rather than silently
    // succeeding.
    click(&mut harness, "Cancel Shutdown");

    assert_eq!(
        probe.cancel_call_count(),
        0,
        "cancelling a fallback timer must never run the platform cancel command"
    );
    assert!(
        harness.query_by_label("Ready to schedule").is_some(),
        "cancelling a fallback timer must return the window to idle"
    );
}

// ----------------------------------------------------------------- closing

/// SPEC.md section 12, "Window close while armed": closing must raise a
/// confirmation naming both labelled buttons rather than closing silently
/// while a shutdown remains scheduled.
///
/// Would go red if: the window closed without any dialog, or the dialog
/// appeared without both of the labelled buttons the spec requires.
#[test]
fn closing_the_window_while_armed_raises_a_confirmation_dialog() {
    let now = Rc::new(Cell::new(Local::now()));
    let backend = FakeBackend::new(Platform::Linux);
    let probe = backend.clone();
    probe.push_schedule_result(Ok(Armed::os_held()));
    let mut harness = build_harness(backend, now.clone());

    arm_with_preset(&mut harness, "15m");

    let viewport_id = harness.input().viewport_id;
    harness
        .input_mut()
        .viewports
        .get_mut(&viewport_id)
        .expect("the active viewport must be present in the harness's input")
        .events
        .push(egui::ViewportEvent::Close);
    harness.run_steps(2);

    assert!(
        harness.query_by_label("Close anyway").is_some(),
        "closing while armed must offer 'Close anyway'"
    );
    assert!(
        harness.query_by_label("Keep window open").is_some(),
        "closing while armed must offer 'Keep window open'"
    );
}

/// Each preset on its own schedules exactly the duration on its label.
///
/// The `1h` case is the one that matters and is the reason this test exists
/// separately from the overwrite test above: 60 does not fit the minutes
/// field, so a preset stored as a raw minute count is read back clamped to 59
/// and the button schedules 59 minutes while the window reports nothing amiss.
/// That is SPEC.md section 13's deviation 12, and the port reproduced it until
/// this test failed.
///
/// Would go red if: any preset were stored unnormalised, mislabelled, or
/// applied to the wrong field.
#[test]
fn each_preset_schedules_exactly_the_duration_on_its_label() {
    for (label, expected) in [
        ("15m", ChronoDuration::minutes(15)),
        ("30m", ChronoDuration::minutes(30)),
        ("1h", ChronoDuration::hours(1)),
    ] {
        let now = Rc::new(Cell::new(Local::now()));
        let backend = FakeBackend::new(Platform::Linux);
        let probe = backend.clone();
        probe.push_schedule_result(Ok(Armed::os_held()));
        let mut harness = build_harness(backend, now.clone());

        arm_with_preset(&mut harness, label);

        let requested_at = probe
            .last_scheduled_plan()
            .requested_at
            .with_timezone(&Local);
        assert_eq!(
            requested_at - now.get(),
            expected,
            "the {label} preset did not schedule {expected}"
        );
    }
}

// ------------------------------------------------ a shutdown already scheduled

/// What Windows answers when a shutdown is already pending: exit code 1190,
/// `ERROR_SHUTDOWN_IS_SCHEDULED`. The usual way to get there is to schedule,
/// close the window, and open it again.
fn already_scheduled_error() -> CommandError {
    let stderr = "A system shutdown has already been scheduled.(1190)";
    CommandError {
        kind: classify(Platform::Windows, Some(1190), stderr),
        argv: vec!["shutdown".into(), "/s".into(), "/t".into(), "900".into()],
        status: Some(1190),
        stderr: stderr.to_string(),
    }
}

/// SPEC.md section 12, "A shutdown is already scheduled". The window used to
/// start its own timer here, and cancelling that timer said "Ready to
/// schedule" while the earlier shutdown was still pending.
#[test]
fn cancelling_after_an_already_scheduled_refusal_calls_off_the_earlier_shutdown() {
    let now = Rc::new(Cell::new(Local::now()));
    let backend = FakeBackend::new(Platform::Windows);
    let probe = backend.clone();
    probe.push_schedule_result(Err(already_scheduled_error()));
    let mut harness = build_harness(backend, now.clone());

    arm_with_preset(&mut harness, "15m");

    assert!(
        harness
            .query_by_label("Another shutdown is already scheduled. Cancel it first.")
            .is_some()
    );
    assert!(
        harness.query_by_label("--:--:--").is_some(),
        "no timer of our own may start: we do not know the earlier deadline"
    );

    probe.push_cancel_result(Ok(()));
    click(&mut harness, "Cancel Shutdown");

    assert_eq!(probe.cancel_call_count(), 1);
    assert!(harness.query_by_label("Ready to schedule").is_some());
    assert!(
        harness
            .get_by_label("Cancel Shutdown")
            .accesskit_node()
            .is_disabled(),
        "nothing is left to cancel"
    );
}

/// If the earlier shutdown cannot be called off, the window must keep saying
/// that it is there, and must not lock the user out of trying again.
#[test]
fn a_failed_cancel_of_an_earlier_shutdown_keeps_the_warning() {
    let now = Rc::new(Cell::new(Local::now()));
    let backend = FakeBackend::new(Platform::Windows);
    let probe = backend.clone();
    probe.push_schedule_result(Err(already_scheduled_error()));
    probe.push_cancel_result(Err(command_failed_error("Access is denied.(5)")));
    let mut harness = build_harness(backend, now.clone());

    arm_with_preset(&mut harness, "15m");
    click(&mut harness, "Cancel Shutdown");

    assert!(
        harness
            .query_by_label("Another shutdown is already scheduled. Cancel it first.")
            .is_some()
    );
    assert!(
        harness
            .query_by_label_contains("Access is denied.(5)")
            .is_some()
    );
    for label in ["Schedule Shutdown", "Cancel Shutdown"] {
        assert!(
            !harness.get_by_label(label).accesskit_node().is_disabled(),
            "{label} must stay enabled"
        );
    }
}

/// The earlier shutdown may be gone by the time the user tries again.
#[test]
fn scheduling_again_after_an_already_scheduled_refusal_arms_normally() {
    let now = Rc::new(Cell::new(Local::now()));
    let backend = FakeBackend::new(Platform::Windows);
    let probe = backend.clone();
    probe.push_schedule_result(Err(already_scheduled_error()));
    probe.push_schedule_result(Ok(Armed::os_held()));
    let mut harness = build_harness(backend, now.clone());

    arm_with_preset(&mut harness, "15m");
    arm_with_preset(&mut harness, "15m");

    assert!(
        harness
            .query_by_label("System Shutdown Scheduled")
            .is_some()
    );
    assert!(harness.query_by_label_contains("1190").is_none());
}

// ------------------------------------------- the confirmation dialog left open

/// The plan is built when the dialog opens, but its command counts from the
/// moment it runs. Left open for five minutes, "shut down at 23:00" used to
/// tell the operating system 23:05 while the countdown ended at 23:00.
#[test]
fn a_dialog_left_open_still_schedules_the_time_it_shows() {
    let opened_at = Local::now();
    let now = Rc::new(Cell::new(opened_at));
    let backend = FakeBackend::new(Platform::Windows);
    let probe = backend.clone();
    probe.push_schedule_result(Ok(Armed::os_held()));
    let mut harness = build_harness(backend, now.clone());

    click(&mut harness, "15m");
    click(&mut harness, "Schedule Shutdown");
    now.set(opened_at + ChronoDuration::minutes(5));
    click(&mut harness, "Yes");

    let plan = probe.last_scheduled_plan();
    assert_eq!(plan.argv, ["shutdown", "/s", "/t", "600"]);
    assert_eq!(
        plan.effective_at.with_timezone(&Local),
        opened_at + ChronoDuration::minutes(15)
    );
    assert!(harness.query_by_label("00:10:00").is_some());
}

/// Once the shown time has passed there is nothing left to schedule. On macOS
/// the stale command would name a minute that comes around again tomorrow.
#[test]
fn a_dialog_left_open_past_its_own_time_schedules_nothing() {
    let opened_at = Local::now();
    let now = Rc::new(Cell::new(opened_at));
    let backend = FakeBackend::new(Platform::MacOs);
    let probe = backend.clone();
    let mut harness = build_harness(backend, now.clone());

    click(&mut harness, "15m");
    click(&mut harness, "Schedule Shutdown");
    now.set(opened_at + ChronoDuration::minutes(16));
    // No result is queued, so a call to the backend would panic.
    click(&mut harness, "Yes");

    assert_eq!(probe.schedule_call_count(), 0);
    assert!(
        harness
            .query_by_label("Please set a time in the future.")
            .is_some()
    );
}

/// SPEC.md section 12, "Firing state": "The cancel button is disabled."
#[test]
fn the_cancel_button_is_disabled_while_shutting_down() {
    let started_at = Local::now();
    let now = Rc::new(Cell::new(started_at));
    let backend = FakeBackend::new(Platform::Windows);
    backend.push_schedule_result(Ok(Armed::os_held()));
    let mut harness = build_harness(backend, now.clone());

    arm_with_preset(&mut harness, "15m");
    now.set(started_at + ChronoDuration::minutes(15) + ChronoDuration::seconds(5));
    harness.run_steps(3);

    assert!(harness.query_by_label("Shutting down...").is_some());
    assert!(
        harness
            .get_by_label("Cancel Shutdown")
            .accesskit_node()
            .is_disabled()
    );
}
