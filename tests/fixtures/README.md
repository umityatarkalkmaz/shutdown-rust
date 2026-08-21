# Golden fixtures for the shutdown Python -> Rust port

These fixtures are **observations**, not derivations. Every value in every file
was produced by actually running
`~/projects/shutdown/python/shutdown_package/core.py`
(via `ShutdownManager`) and, for two `gui.py` behaviours, real `PyQt6.QtCore.QTime`
objects. Nothing here was hand-computed and presented as a measurement.

## How they were produced

### `core.py` scenarios (schedule/cancel/trigger)

A fake `shutdown` (and a fake `killall`, for the macOS `cancel_shutdown` path)
were placed ahead of the real ones on `PATH`:

```sh
# fakebin/shutdown
#!/bin/sh
printf '%s\n' "$@" >> "$FAKE_LOG"
exit "${FAKE_EXIT:-0}"

# fakebin/killall
#!/bin/sh
printf '%s\n' "$@" >> "$FAKE_LOG_KILLALL"
exit "${FAKE_EXIT:-0}"
```

A harness script imported `ShutdownManager`, set `m.os_type` directly to
`"Windows"`, `"Linux"`, `"Darwin"`, or the unsupported value `"Plan9"` (the
platform branch is chosen purely by that attribute, so all four are observable
from this Linux container), attached a `logging.Handler` to
`shutdown_package.core`'s logger, called the method under test, and recorded:

- the exact argv lines the fake binary received (order preserved, one arg per
  line, via `$FAKE_LOG` / `$FAKE_LOG_KILLALL`),
- the Python return value (`repr()`'d, since `cancel_shutdown` and
  `trigger_immediate_shutdown` return `None` and that needed to be distinguished
  from "value not captured"),
- every log record's level and formatted message,
- whether an exception escaped the call, and its type/message.

The "absent from PATH" scenarios use a `PATH` containing **only** an empty
directory (not the empty directory chained in front of the real system `PATH`).
An earlier draft of the harness chained the empty dir in front of the real
`PATH`, which meant "absent" scenarios silently fell through to the *real*
system `shutdown`/`killall` binaries. That was only harmless here because this
container has no working systemd/dbus, so the real `shutdown` failed to
connect and never actually scheduled anything — but it was still a real
process execution against production commands, exactly what the brief said
never to do. Fixed before any fixture was recorded from it; flagging so nobody
copies that pattern in the Rust test harness.

Harness scripts: none are checked into this repo (scratch-only, per
instructions). They lived under the session scratchpad at
`harness/run_scenarios.py`, `harness/macos_time.py`, `harness/gui_time.py`.

### `gui.py` scenarios

PyQt6 **installed successfully** in a scratch virtualenv (`pip install PyQt6`,
no errors). `QTime` works without a `QApplication` or a display, so both
gui.py behaviours in the brief were directly observable:

- `gui_specific_time.json` runs the literal statements from
  `ShutdownTimer.schedule_shutdown`'s "Specific Time Mode" branch (lines
  148-161 of `gui.py`) and its `h_display`/`m_display`/`s_display` formatting
  (lines 168-170), using real `QTime.currentTime()` and real `QTime(h, m, s)`
  target objects — not a reimplementation of the arithmetic.
- `macos_hhmm_formatting.json` runs `ShutdownManager.schedule_shutdown` with
  `os_type = "Darwin"` and records the `HH:MM` string the fake `shutdown -h`
  actually received, paired with `datetime.now()` immediately before and after
  the call.

## Fixture files

| File | Scenarios | Covers |
|---|---|---|
| `schedule_shutdown_valid_seconds.json` | 32 | `schedule_shutdown` for seconds in `{0,1,30,59,60,61,3600,86400}` x 4 `os_type`s |
| `schedule_shutdown_invalid_seconds.json` | 24 | `schedule_shutdown` for `{-1, 86401, "abc", None, 3.7, True}` x 4 `os_type`s |
| `schedule_shutdown_process_failure.json` | 8 | fake exits non-zero, and fake absent from `PATH`, x 4 `os_type`s |
| `cancel_shutdown.json` | 12 | fake exit 0 / non-zero / absent, x 4 `os_type`s |
| `trigger_immediate_shutdown.json` | 12 | fake exit 0 / non-zero / absent, x 4 `os_type`s |
| `macos_hhmm_formatting.json` | 3 | `Darwin` `HH:MM` string paired with the `datetime.now()` it was taken at |
| `gui_specific_time.json` | 5 | gui.py's specific-time `total_seconds` computation and `HH:MM:SS` display text |

**Total: 96 scenario objects.**

Each scenario object has `name`, `why`, `input`, and `observed` fields (plus
`nondeterministic: true` on the two timing files). Nothing was renamed or
reshaped between "what the harness captured" and "what's in the file" beyond
splitting one big `results.json` into these topic files and adding the two
timing files as-is.

## Clock-relative fixtures (read this before writing assertions)

**19 scenario objects embed a wall-clock-dependent value and must never be
asserted against a hard-coded string.** Each one carries
`"nondeterministic": true` plus one or two ISO-8601 `datetime.now()` readings
taken immediately around the call (`datetime_now_before_call_isoformat` /
`datetime_now_after_call_isoformat`, or `_before_isoformat` /
`_after_isoformat` in `gui_specific_time.json`). A Rust test must **derive**
the expected string from the recorded instant at assertion time, not compare
against the literal string that happened to be captured when the fixture was
recorded.

For the `schedule_shutdown` Darwin scenarios, the expected `HH:MM` is
`(instant + seconds).strftime("%H:%M")` for `instant` in
`{datetime_now_before_call_isoformat, datetime_now_after_call_isoformat}`
(the real call landed somewhere between the two, sub-millisecond apart in
practice, so computing from either bound and accepting either result is the
correct way to avoid a flaky assertion at a minute boundary). For
`gui_specific_time.json`, use `qtime_now_msecsSinceStartOfDay` /
`secs_now` the same way — the recorded `secs_now`/`secs_target` are exact
integers, not something to re-derive from a floating clock read, so those are
safe to assert on directly; only the *display string that would be shown for
a freshly-run scenario* is clock-relative, not the numbers already captured
in this file.

The 19 clock-relative scenario objects:

- `macos_hhmm_formatting.json` — all 3 entries (`macos_hhmm_seconds_0_same_minute`,
  `macos_hhmm_seconds_crosses_minute_boundary`, `macos_hhmm_seconds_3600_one_hour_later`)
- `gui_specific_time.json` — all 5 entries
- `schedule_shutdown_valid_seconds.json` — the 8 Darwin entries
  (`schedule_shutdown_Darwin_0s`, `_1s`, `_30s`, `_59s`, `_60s`, `_61s`,
  `_3600s`, `_86400s`)
- `schedule_shutdown_invalid_seconds.json` — 2 Darwin entries
  (`schedule_shutdown_Darwin_invalid_3_7`, `schedule_shutdown_Darwin_invalid_True`
  — these are the two validator-accepted "invalid" values that actually
  schedule, per surprise #1 below, so they carry a real Darwin `HH:MM` too)
- `schedule_shutdown_process_failure.json` — 1 Darwin entry
  (`schedule_shutdown_Darwin_fake_nonzero_exit` — the `HH:MM` appears inside
  the `CalledProcessError` message text as well as the argv)

Everything else in `schedule_shutdown_invalid_seconds.json` (the 4 genuinely
rejected Darwin values: `-1`, `86401`, `"abc"`, `None`) and
`schedule_shutdown_process_failure.json`'s `schedule_shutdown_Darwin_fake_absent`
are **not** clock-relative — validation fails, or the binary is missing,
before `datetime.now()` is ever read, so there is no `HH:MM` to compute and no
`nondeterministic` flag on those entries.

An earlier version of this fixture set recorded the 11 `schedule_shutdown`
Darwin entries with a bare frozen `HH:MM` string and no clock reading at all
— caught in review before merge, all 11 re-recorded (fresh `datetime.now()`
readings, not back-filled from the frozen run) to match the
`macos_hhmm_formatting.json` model. The other 77 `core.py` scenarios were
verified independently against the Python original and left untouched.

## Surprises found while recording (report these to the lead, don't fix them here)

1. **`schedule_shutdown`'s validator accepts `3.7` and `True`.**
   `_validate_seconds` checks `isinstance(seconds, (int, float))` then does
   `int(seconds)`. `3.7` truncates to `3` and is scheduled normally
   (`schedule_shutdown_invalid_seconds.json`, name
   `schedule_shutdown_Linux_invalid_3_7`: return `True`, log
   `"Shutdown scheduled via Linux with argument +1 (3 seconds)."`). `True` is
   `isinstance(True, int)` in Python, so it becomes `1` second and is also
   accepted (`schedule_shutdown_Linux_invalid_True`: return `True`, log
   `"...+1 (1 seconds)."`). The brief listed both as "values the validator
   rejects" — that assumption is wrong for the actual code; only `-1`, `86401`,
   `"abc"`, and `None` are actually rejected.

2. **`cancel_shutdown` and `trigger_immediate_shutdown` are silently no-ops for
   an unsupported `os_type`.** Unlike `schedule_shutdown`, which has an
   `else: logger.warning("Unsupported OS: %s", ...); return False`,
   `cancel_shutdown`'s and `trigger_immediate_shutdown`'s `if/elif` chains have
   no `else` branch. For `os_type = "Plan9"` both methods do nothing at all:
   no subprocess call, no log record of any kind, return `None`. See
   `cancel_shutdown.json` / `trigger_immediate_shutdown.json`,
   `*_Plan9_*` entries — `log_records` is `[]` in every one.

3. **gui.py's specific-time branch treats "target equals now to the second" as
   "target is in the past".** The condition is strictly `secs_target >
   secs_now`; equality takes the `else` ("assume tomorrow") branch, producing
   `total_seconds == 86400` (a full day), and the display formatting doesn't
   clamp: `h_display = 86400 // 3600 == 24`, formatted as `"24:00:00"` (not
   `"00:00:00"`). See `gui_specific_time.json`, name
   `gui_specific_time_target_equals_now_exact_second`.

4. **`trigger_immediate_shutdown` re-raises exceptions after logging them.**
   Confirmed for `CalledProcessError` (Windows, non-zero exit),
   `FileNotFoundError` (any OS, binary absent), and the `RuntimeError` raised
   for Linux when the underlying `shutdown -h now` fails
   (`"Could not execute shutdown. Please run app with sudo."`). All three are
   captured with `exception.type` / `exception.message` in
   `trigger_immediate_shutdown.json`.

5. **Darwin's `trigger_immediate_shutdown` AppleScript fallback logs an INFO
   message ("Trying AppleScript fallback for macOS shutdown.") before
   attempting `osascript`**, and since `osascript` doesn't exist on this Linux
   container, that attempt raises `FileNotFoundError: [Errno 2] No such file
   or directory: 'osascript'`, which propagates out of the method (matching
   surprise #4). This is an honest observation of "no osascript available",
   not a macOS-specific derivation — see the note on `osascript` below.

## What could not be observed / is flagged as nondeterministic

- **The macOS `HH:MM` string and the gui.py `HH:MM:SS` computation both depend
  on the wall clock at the moment the harness ran.** Every scenario in
  `macos_hhmm_formatting.json` and `gui_specific_time.json` records the exact
  `datetime.now()` (or `QTime.currentTime()`) read immediately before (and
  after, for the macOS ones) the call, specifically so the Rust test can
  reconstruct/verify the relationship rather than asserting a frozen string.
  These are marked `"nondeterministic": true` in the fixture files themselves.
- **`osascript`'s real behaviour, on an actual macOS host or behind a fake
  that exits non-zero, was not observed and is not in these fixtures.**
  This container has no `osascript` binary at all (`command -v osascript`
  finds nothing), so the only Darwin AppleScript-fallback behaviour captured
  (`trigger_immediate_shutdown.json`, `trigger_immediate_shutdown_Darwin_fake_nonzero_exit`)
  is the `FileNotFoundError: [Errno 2] No such file or directory: 'osascript'`
  path — i.e. "osascript isn't installed at all". Whether a *present* fake
  `osascript` that exits 0, or one that exits non-zero, or the real macOS
  AppleScript permission dialog, behaves any differently was never exercised.
  A Rust test must not assume anything about those paths from this fixture
  set; treat them as an open gap, not as implicitly "same as FileNotFoundError".
- **PyQt6 install and `QTime` behaviour**: installed and ran without issue in
  this environment; nothing was left unobserved here, contrary to what the
  brief anticipated as a possible failure mode. Recorded for completeness in
  case a different environment fails the install.
- **Process IDs, real OS scheduling side effects, and Windows'
  `subprocess.CREATE_NO_WINDOW` constant's actual effect** were not observed
  (this container is Linux; `creationflags` is `0` off Windows per the brief,
  which is why the Windows branch runs at all here — but whether
  `CREATE_NO_WINDOW` itself does anything was never exercised).
