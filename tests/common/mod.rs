//! Shared test infrastructure: fixture loading and a fake `ShutdownBackend`.
//!
//! This file is *not* a test binary itself (`tests/common/mod.rs`, not
//! `tests/common.rs`, is the standard way to share code between integration
//! test crates without cargo trying to run it as its own suite). Each test
//! file that needs it declares `mod common;`.

#![allow(dead_code)]
// Not every test file uses every helper.
// `allow-unwrap-in-tests` covers `#[test]` functions only, not the helpers here.
#![allow(clippy::unwrap_used)]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;

use chrono::{DateTime, Duration, Local};
use serde_json::Value;

use shutdown_timer::app::Pending;
use shutdown_timer::backend::{Armed, CommandError, Plan, Platform, ShutdownBackend};
use shutdown_timer::schedule::Delay;

/// Builds a `Pending` directly, bypassing `Timer::prepare`, so a test controls
/// `requested_at`/`effective_at` precisely without first driving it through
/// the UI input fields.
pub fn make_pending(
    now: DateTime<Local>,
    delay_seconds: u32,
    effective_offset: Duration,
) -> Pending {
    Pending {
        plan: Plan {
            argv: vec!["shutdown".to_string(), "-h".to_string(), "+1".to_string()],
            requested_at: now.fixed_offset(),
            effective_at: (now + effective_offset).fixed_offset(),
        },
        delay: Delay::new(u64::from(delay_seconds)).expect("test built an out-of-range delay"),
    }
}

/// Loads one of the recorded fixture files under `tests/fixtures/` and
/// returns its scenario array as raw JSON. Kept untyped (`serde_json::Value`)
/// rather than a fixed struct per file, because the `observed` shape differs
/// across files and a loose accessor is a smaller surface to keep in sync
/// with the recordings than half a dozen near-duplicate structs.
pub fn load_fixture(file_name: &str) -> Vec<Value> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(file_name);
    let raw = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("could not read fixture {}: {e}", path.display()));
    serde_json::from_str(&raw)
        .unwrap_or_else(|e| panic!("could not parse fixture {}: {e}", path.display()))
}

/// Finds a single named scenario inside a loaded fixture array. Panics loudly
/// rather than returning `Option`, since a missing scenario name means the
/// test itself is wrong, not something a test should handle gracefully.
pub fn scenario<'a>(scenarios: &'a [Value], name: &str) -> &'a Value {
    scenarios
        .iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("no fixture scenario named {name:?}"))
}

/// The recorded `fake_shutdown_argv_lines` (or `hh_mm_arg_from_argv`'s
/// sibling field) as owned strings, panicking if the fixture recorded no
/// argv at all (i.e. the fake binary was never invoked in that scenario).
pub fn recorded_argv(scenario: &Value, field: &str) -> Vec<String> {
    scenario["observed"][field]
        .as_array()
        .unwrap_or_else(|| panic!("fixture scenario has no array at observed.{field}: {scenario}"))
        .iter()
        .map(|v| {
            v.as_str()
                .expect("argv element is not a string")
                .to_string()
        })
        .collect()
}

/// Compares a [`Plan`]'s argv against a fixture's recorded argv, skipping the
/// program name the fixtures never recorded. `Plan::argv` puts the program
/// name at index 0; the Python harness only ever logged the *arguments*
/// passed after it.
pub fn assert_argv_tail_matches(plan_argv: &[String], fixture_argv: &[String]) {
    assert_eq!(
        &plan_argv[1..],
        fixture_argv,
        "plan argv tail (excluding program name) did not match the recorded fixture argv"
    );
}

/// Shared state behind [`FakeBackend`]. Kept in an `Rc<RefCell<_>>` so a test
/// can hold on to a handle *after* moving a `FakeBackend` into `Timer::new`
/// (which takes the backend by value and exposes no accessor for it) and
/// still inspect what the state machine did to it.
struct Inner {
    platform: Platform,
    schedule_calls: Vec<Plan>,
    schedule_results: VecDeque<Result<Armed, CommandError>>,
    cancel_call_count: u32,
    cancel_results: VecDeque<Result<(), CommandError>>,
    immediate_call_count: u32,
    immediate_results: VecDeque<Result<(), CommandError>>,
}

/// A `ShutdownBackend` that never touches the operating system. Records every
/// call it receives and hands back exactly the result the test queued for it,
/// so the state machine can be driven through failures a real backend could
/// only produce by actually failing to shut a machine down.
///
/// Cloning shares the same underlying recorder (it is an `Rc` handle), so a
/// test keeps a clone to inspect calls after the original is consumed by
/// `Timer::new`.
#[derive(Clone)]
pub struct FakeBackend(Rc<RefCell<Inner>>);

impl FakeBackend {
    pub fn new(platform: Platform) -> Self {
        FakeBackend(Rc::new(RefCell::new(Inner {
            platform,
            schedule_calls: Vec::new(),
            schedule_results: VecDeque::new(),
            cancel_call_count: 0,
            cancel_results: VecDeque::new(),
            immediate_call_count: 0,
            immediate_results: VecDeque::new(),
        })))
    }

    /// Queues the result the next call to `schedule` will return.
    pub fn push_schedule_result(&self, result: Result<Armed, CommandError>) {
        self.0.borrow_mut().schedule_results.push_back(result);
    }

    /// Queues the result the next call to `cancel` will return.
    pub fn push_cancel_result(&self, result: Result<(), CommandError>) {
        self.0.borrow_mut().cancel_results.push_back(result);
    }

    /// Queues the result the next call to `immediate` will return.
    pub fn push_immediate_result(&self, result: Result<(), CommandError>) {
        self.0.borrow_mut().immediate_results.push_back(result);
    }

    pub fn schedule_call_count(&self) -> usize {
        self.0.borrow().schedule_calls.len()
    }

    pub fn last_scheduled_plan(&self) -> Plan {
        self.0
            .borrow()
            .schedule_calls
            .last()
            .expect("schedule() was never called")
            .clone()
    }

    pub fn cancel_call_count(&self) -> u32 {
        self.0.borrow().cancel_call_count
    }

    pub fn immediate_call_count(&self) -> u32 {
        self.0.borrow().immediate_call_count
    }
}

impl ShutdownBackend for FakeBackend {
    fn platform(&self) -> Platform {
        self.0.borrow().platform
    }

    fn schedule(&mut self, plan: &Plan) -> Result<Armed, CommandError> {
        let mut inner = self.0.borrow_mut();
        inner.schedule_calls.push(plan.clone());
        inner
            .schedule_results
            .pop_front()
            .expect("test did not queue a schedule() result before driving the timer to it")
    }

    fn cancel(&mut self, _armed: Armed) -> Result<(), CommandError> {
        let mut inner = self.0.borrow_mut();
        inner.cancel_call_count += 1;
        inner
            .cancel_results
            .pop_front()
            .expect("test did not queue a cancel() result before driving the timer to it")
    }

    fn immediate(&mut self) -> Result<(), CommandError> {
        let mut inner = self.0.borrow_mut();
        inner.immediate_call_count += 1;
        inner
            .immediate_results
            .pop_front()
            .expect("test did not queue an immediate() result before driving the timer to it")
    }
}

/// Environment variable a self-relaunching test sets on its child so the
/// child branch is unambiguous: the child, not just the environment variable
/// being present, is what proves execution reached the isolated-`PATH` code.
pub const ISOLATE_ENV: &str = "SHUTDOWN_TIMER_ISOLATED_CHILD";

/// Writes a fake `shutdown` executable into `dir`, in the same shape the
/// fixtures were recorded with: it appends its argv (one per line) to
/// `$FAKE_LOG` and exits with `$FAKE_EXIT` (default 0).
#[cfg(unix)]
pub fn write_fake_shutdown(dir: &std::path::Path) {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    let path = dir.join("shutdown");
    let mut file = std::fs::File::create(&path).expect("create fake shutdown");
    writeln!(file, "#!/bin/sh").unwrap();
    writeln!(file, "printf '%s\\n' \"$@\" >> \"$FAKE_LOG\"").unwrap();
    // Also emits stderr, unlike the fixture-recording harness's fake: tests
    // in this suite need real stderr content to assert `CommandError::stderr`
    // against, which the fixtures README's original harness never needed.
    writeln!(
        file,
        "if [ -n \"$FAKE_STDERR\" ]; then printf '%s' \"$FAKE_STDERR\" >&2; fi"
    )
    .unwrap();
    writeln!(file, "exit \"${{FAKE_EXIT:-0}}\"").unwrap();
    drop(file);

    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&path, perms).unwrap();
}

/// Writes a fake executable named `name` into `dir`, controlled by an
/// environment variable prefix (`{prefix}_LOG`, `{prefix}_EXIT`,
/// `{prefix}_STDERR`) rather than the fixed `FAKE_*` names `write_fake_shutdown`
/// uses. Needed so two independent fakes on the same isolated `PATH` -- e.g.
/// `shutdown` and `osascript`, for macOS's second immediate-shutdown route --
/// can be given different exit codes and stderr text in the same test.
#[cfg(unix)]
pub fn write_fake_executable(dir: &std::path::Path, name: &str, env_prefix: &str) {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    let log_var = format!("{env_prefix}_LOG");
    let exit_var = format!("{env_prefix}_EXIT");
    let stderr_var = format!("{env_prefix}_STDERR");

    let path = dir.join(name);
    let mut file = std::fs::File::create(&path).expect("create fake executable");
    writeln!(file, "#!/bin/sh").unwrap();
    writeln!(file, "printf '%s\\n' \"$@\" >> \"${log_var}\"").unwrap();
    writeln!(
        file,
        "if [ -n \"${stderr_var}\" ]; then printf '%s' \"${stderr_var}\" >&2; fi"
    )
    .unwrap();
    writeln!(file, "exit \"${{{exit_var}:-0}}\"").unwrap();
    drop(file);

    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&path, perms).unwrap();
}
