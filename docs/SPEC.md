# Shutdown Timer — Rust Implementation Specification

## 1. Purpose

The application is a desktop GUI shutdown timer for Windows, Linux, and macOS. It offers two modes to schedule system shutdown:

- **Duration mode**: The user specifies a delay in hours, minutes, and seconds.
- **Specific-time mode**: The user selects a clock time of day; the shutdown targets the next occurrence of that local time.

The application requests the operating system to schedule the shutdown, then displays a live countdown to the user. It provides a cancel button to abort the scheduled shutdown before it fires.

The Rust port preserves the product identical in shape to the Python original; this is not a redesign.

---

## 2. Command-line interface

Beyond the two flags below, there is no command-line interface. This is a GUI application.

- `--version`: Print `shutdown-timer <version>` and exit with code 0.
- `--help`: Print usage text and exit with code 0.
- Anything else: print the usage text to stderr and exit non-zero. An
  unrecognised argument is rejected rather than ignored — opening the window
  anyway would let a mistyped flag look like it worked.

---

## 3. Limits and validation

Maximum shutdown delay is `86400` seconds (24 hours), a limit carried unchanged from the Python original.

Duration mode must be constrained by this limit. The UI must be designed so that no user input can produce a duration exceeding this bound — the user interface itself should prevent the submission of a request the core would reject.

This differs from the Python original, which allows the hours spinner to reach 99, minutes to reach 59, and seconds to reach 59, yielding a request of 99 × 3600 + 59 × 60 + 59 = **359999** seconds. The port eliminates this gap by constraining the inputs.

Specific-time mode cannot exceed the 24-hour limit by construction. The furthest instant it can name is the same clock minute tomorrow, which is at most 86400 seconds away. It requires no explicit cap.

---

## 4. Duration mode

The user selects three values: hours (H), minutes (M), seconds (S). The requested duration is `H * 3600 + M * 60 + S` seconds.

Three preset buttons set the duration to 15 minutes, 30 minutes, and 1 hour
respectively. Each preset replaces the whole duration -- it does not add to
what is already there -- and is stored normalised into hours and minutes,
with seconds zero. The `1h` preset is therefore one hour and zero minutes,
not sixty minutes: the minutes field cannot hold 60, so a raw minute count
would be read back clamped to 59 and the button would quietly schedule 59
minutes. The Python original stores the raw count and has exactly that
defect; see section 13.

A duration of zero seconds is rejected with the message: "Please set a time in the future."

---

## 5. Specific-time mode

The user selects a wall-clock time of day in 24-hour format: `HH:MM`.

The target is the **next local occurrence** of that time:

- If the time is later today (in the user's local time zone), the target is today at that time.
- If the time has already passed today, the target is tomorrow at that time.
- If the selected time is exactly the current minute (same HH:MM), the target is tomorrow.

### Ambiguous local times (DST fall back)

When clocks are set backward (entering standard time), an hour repeats. A local time like `01:30` occurs twice that day.

When the user selects an ambiguous time, use the **earlier** of the two
instants — among those that have not already happened.

The qualifier is load-bearing and was missing from an earlier draft. Inside the
repeated hour itself, the wall clock still shows a target later in that hour as
ahead, while the earlier of its two instants is already behind. Taking "the
earlier" unconditionally there gives an answer in the past, and the next
occurrence then lands on the following day — more than 24 hours away, because
that day is 25 hours long, so the request is refused as too long. A user who
picked a time thirty minutes ahead is told it is out of range.

Stated as one rule: **the target is the earliest instant, strictly after now, at
which the local clock reads the chosen time.** Ambiguity and the day boundary
both fall out of it.

### Nonexistent local times (DST spring forward)

When clocks are set forward (entering daylight time), an hour is skipped. A local time like `02:30` may not exist that day.

When the user selects a nonexistent time, reject the request with an error naming the gap. The message is exactly:

```
Local time {time} does not exist: the clock jumps from {gap_start} to {gap_end}.
```

This is the wording, not an illustration of it -- an earlier draft of this
section gave a different sentence, which is the kind of drift that leaves a
reader unsure which document is authoritative.

The port does not silently pick a neighbouring instant.

---

## 6. Requested time versus effective time

Two of the three platforms cannot schedule a shutdown to the second:

- Linux's `shutdown -h +N` accepts only whole minutes.
- macOS's `shutdown -h HH:MM` accepts only the minute of the day.
- Windows's `shutdown /s /t <seconds>` accepts seconds directly.

The Python original hides this discrepancy. It shows a countdown for the number of seconds the user requested while the OS is holding a different deadline. The countdown reaches zero and nothing happens, or the machine shuts down before it does.

In the Rust port every scheduling call yields two distinct instants:

- **`requested_at`**: The exact instant the user asked for (to the second).
- **`effective_at`**: The exact instant the operating system will actually act on.

**The countdown always counts down to `effective_at`, never to `requested_at`.** When the two differ, the UI displays the effective time to the user.

### Rounding rules

The principle shared across platforms is: **never round down.** Rounding down can place the deadline in the past, causing the shutdown to occur roughly 24 hours late — the exact failure mode the original suffers on macOS.

The two Unix platforms round *different quantities*:

#### Linux

Linux takes a *duration*: `shutdown -h +N` fires N minutes from when the command runs.

`effective_at = now + ceil(requested_seconds / 60) minutes`

The **duration** is rounded up. Example: at 09:30:45, a 30-second request rounds to ceil(30/60) = 1 minute, so the shutdown fires at 09:31:45.

#### macOS

macOS takes an *absolute minute of the day*: `shutdown -h HH:MM`.

`effective_at = requested_at rounded up to the next whole minute`

The **deadline** is rounded up. Example: at 09:30:45, a 30-second request targets 09:31:15, which rounds up to 09:32:00. This differs from Linux by up to 59 seconds.

#### Windows

Windows accepts seconds directly, so `effective_at == requested_at`.

---

## 7. Platform backends

### Windows

- **Schedule**: `shutdown /s /t <seconds>` where `<seconds>` is the requested duration. The command returns immediately; the system holds the timer in the background.
- **Immediate shutdown**: `shutdown /s /f /t 0`.
- **Open programs**: closed by force in both cases, and unsaved work is lost. Windows implies `/f` when the time-out is greater than 0, so the schedule command does not name it. At 0 it is not implied, so the immediate command does.
- **Cancel**: `shutdown /a`.
- **Console suppression**: The console window is suppressed (equivalent to `CREATE_NO_WINDOW` flag).
- **Effective time**: `effective_at == requested_at`.
- **Program location**: `shutdown.exe` is started by its full path, `%SystemRoot%\System32\shutdown.exe`. A bare name is searched for in the application's own folder first, so a `shutdown.exe` placed next to the downloaded binary would run instead of the real one. Logs and error messages show the short name.

### Linux

- **Schedule**: `shutdown -h +<minutes>`, where `<minutes>` is ceil(requested_seconds / 60). The command returns immediately; systemd's shutdown daemon takes over and holds the timer.

  There is no zero case. A delay of zero is rejected when the request is made (section 3), so a scheduling command is never built for one; powering off now is a separate operation with its own command, below.
- **Immediate shutdown**: `shutdown -h now`.
- **Cancel**: `shutdown -c`.

### macOS

- **Schedule**: `shutdown -h <HH:MM>`, where `HH:MM` is the effective time — the requested instant rounded up to the next whole minute. As on Linux, there is no zero case.
- **Immediate shutdown**: `shutdown -h now`, and if that is refused,
  `osascript -e 'tell application "System Events" to shut down'`. The second
  route asks the logged-in session to shut down and does not need the privilege
  the first was denied, so it is the fallback timer's one real chance of working
  on macOS. The original has this and the port keeps it. If the second route
  succeeds the operation succeeds, however loudly the first failed -- the machine
  is going down, and reporting an error there would tell the user their machine
  is still running seconds before it powers off. If both fail, the error shown is
  the *first* command's, since that is the one that explains why the machine is
  still running; the second's failure is logged rather than dropped. Windows and Linux have no second route.
- **Long-lived process**: The macOS `shutdown` command does not detach; it remains a child process until the deadline. The port spawns it without waiting for it to end and keeps the child process handle.
- **Refusal**: Without root, `shutdown` prints `NOT super-user` and exits at once, although spawning it succeeded. The port therefore watches the child for half a second; a non-zero exit in that time is a failed schedule like on any other platform, and the fallback timer of section 10 takes over.
- **Cancel**: Terminate the specific child process that was spawned. Do **not** use `killall shutdown`, which would signal any unrelated `shutdown` process on the machine.
- **Exit behaviour**: If the application exits while a shutdown is pending, the child process is left running, so the scheduled shutdown still occurs.

All three platforms differ in shape: scheduling returns a handle (or handle-like value) that owns the platform-specific state and cancellation mechanism.

---

## 8. Outcomes and error kinds

Scheduling a shutdown can fail in several distinguishable ways. Each is represented by an error kind, and each receives a different UI message:

| Error kind | Meaning | Example |
|---|---|---|
| `Validation` | The request was out of range, malformed, or invalid according to this spec (e.g., nonexistent DST time). | "Local time 02:30 does not exist due to DST transition." |
| `NotPermitted` | The operating system refused the request due to insufficient privilege. | "(Specific message varies by OS.)" |
| `AlreadyScheduled` | Windows already holds a scheduled shutdown and accepts no second one. | "A system shutdown has already been scheduled.(1190)" |
| `CommandNotFound` | The `shutdown` program (or required tool) is not available on this system. | "shutdown: command not found" |
| `CommandFailed` | The command ran but exited with a failure status. The error carries the exit status and stderr output. | "shutdown failed with exit code 1: Device or resource busy" |

**Validation errors must never be reported as permission problems.** The Python original prints "likely missing sudo/admin rights" for every failure, including out-of-range input, which is simply false. The Rust port distinguishes between these error kinds so that the UI can show an accurate message.

### How error kinds are detected

- **`CommandNotFound`**: The process could not be launched because the program does not exist. This is reliable on every platform — it comes from the spawn operation failing, not from parsing output.

- **`Validation`**: Decided entirely inside the port before any command runs. This is reliable.

- **`NotPermitted`**: This is detected **heuristically, and the spec must acknowledge the limitation.** On Windows, exit code 5 (`ERROR_ACCESS_DENIED`) is a genuine, reliable signal. On Linux and macOS there is no exit code that distinguishes permission failures, so the port matches known stderr substrings:
  - systemd (Linux): "Access denied" and "Interactive authentication required"
  - BSD (macOS): "NOT super-user"
  
  This matching is **locale-sensitive** and will misclassify errors when the system is configured in a non-English locale. No behaviour is permitted to depend on `NotPermitted` detection being reliable. It changes only the wording shown to the user; behaviour must work correctly whether the detection succeeds or fails.

- **`AlreadyScheduled`**: Exit code 1190 (`ERROR_SHUTDOWN_IS_SCHEDULED`) on Windows. Reliable, so behaviour may depend on it.

- **`CommandFailed`**: Everything else — any command that ran and produced an exit code other than zero without matching one of the above patterns. It carries exit status and stderr verbatim.

**Consequence**: Because `NotPermitted` cannot be detected reliably on Unix platforms, **no behaviour is allowed to depend on it.** It changes only the UI message. Behaviour gated on a heuristic is a defect waiting to happen.

---

## 9. Cancellation

Calling cancel returns a result indicating whether the shutdown was actually called off:

- **Success**: The shutdown was cancelled. The system is not scheduled to shut down.
- **Failure**: The cancellation failed. The system remains scheduled to shut down.

**The UI leaves the armed state only when cancellation succeeds.** If cancellation fails, the UI stays armed, the countdown continues, and the UI shows an error message explaining that the machine is still scheduled to die.

This corrects a defect in the Python original. The original unconditionally resets its labels to "Ready to schedule" regardless of whether cancellation succeeded, including on the macOS path where its own log line admits nothing was cancelled. The user is told they are safe while the machine is still scheduled to die.

On Windows, `shutdown /a` fails with an error when nothing is scheduled. Because the port only cancels when its own state says something is armed, that failure is a genuine failure and is reported to the user as such.

**A shutdown the application did not set can be cancelled too**, after Windows
has refused a new one because of it (section 12, "A shutdown is already
scheduled"). It runs the same cancel command. If that fails, the warning stays
and the user can try again.

**Cancelling a fallback timer is a separate case and always succeeds.** In
fallback mode nothing was ever scheduled with the operating system, so there is
nothing to cancel there: the port stops its own timer and returns to idle
without running any command. It must **not** run the platform cancel command in
this state. Doing so would fail -- correctly, since nothing is scheduled -- and
the rule above would then refuse to leave the armed state, locking the user into
a countdown they cannot stop.

---

## 10. The in-app fallback timer

When the OS refuses to schedule, the Python original starts an in-app countdown and, when it reaches zero, calls the same shutdown command that just failed. It will fail again. The user waits for hours for a shutdown that was never going to happen.

In the Rust port:

- The fallback timer is offered for **any failure where retrying could plausibly succeed** — `NotPermitted` and `CommandFailed`. It is never offered for `Validation` (the request itself is impossible, retrying changes nothing) or `CommandNotFound` (there is no command to retry), nor for `AlreadyScheduled` (the machine is going to shut down, at a time the application does not know).
- If the deadline is found to have passed more than 120 seconds ago, the shutdown is **skipped**, and the user is told so. This happens when the machine was asleep at the deadline. Powering off right after someone woke it, hours late, is not what they asked for.
- The fallback's UI label always carries the actual error text from the failure, never a guess about its cause. This fixes the original's real defect — a validation error silently becoming an hour-long timer, described to the user as a privilege problem.
- If the shutdown fails when the fallback timer reaches zero, the failure is shown prominently. It is never swallowed.

---

## 11. The countdown

The countdown is computed from a stored deadline instant on every update, not by decrementing a counter each tick.

Tick-accumulated countdowns drift whenever a frame is late and lose time entirely across a suspend/resume cycle. By storing the deadline instant and recomputing the remaining time on each update tick, the displayed countdown stays accurate regardless of frame timing or system sleep.

The format is `HH:MM:SS`.

---

## 12. UI states and transitions

The application has three UI states: **idle**, **armed**, and **firing**.

**Idle state:**
- The two tabs and the schedule button are enabled.
- The cancel button is disabled.
- Status line reads "Ready to schedule".
- Countdown reads "--:--:--".
- Countdown colour is blue (`#89b4fa`).

"OS scheduled" below means the platform accepted the schedule through whatever
mechanism that platform uses -- a system-held timer on Windows and Linux, a live
child process on macOS. It is one state, not three; the difference is carried by
the handle scheduling returns, not by the user interface, which has nothing
different to show.

**A shutdown is already scheduled** (a variant of idle, Windows only):
- Entered when scheduling fails with `AlreadyScheduled`. The usual way there is to schedule, close the window and open it again.
- Status line reads "Another shutdown is already scheduled. Cancel it first."
- Below it, the error text from the scheduling failure.
- Countdown reads "--:--:--": the earlier deadline is not known.
- The cancel button is enabled and calls that shutdown off. The schedule button stays enabled, because the earlier shutdown may be gone by then.

**Armed state (OS scheduled):**
- The two tabs and the schedule button are disabled.
- The cancel button is enabled.
- Status line reads "System Shutdown Scheduled".
- Countdown counts down to `effective_at`.
- Countdown colour is red (`#f38ba8`).

**Armed state (fallback timer):**
- The two tabs and the schedule button are disabled.
- The cancel button is enabled.
- Status line reads: `"OS refused — in-app timer. Keep this window open; the shutdown may fail again."`
- Below the status line, the error text from the scheduling failure.
- Countdown counts down to the in-app deadline.
- Countdown colour is yellow (`#f9e2af`).

**Firing state:**
- The two tabs and the schedule button remain disabled.
- The cancel button is disabled.
- Status line reads "Shutting down...".
- Countdown reads `00:00:00`. It does not run negative: `HH:MM:SS` has no
  meaning below zero, and a clock counting backwards past the deadline tells the
  user nothing they can act on.
- Countdown colour remains at its current value (red or yellow).

What entering this state *does* differs by how the shutdown was armed:

- **OS scheduled**: nothing. The operating system already holds the deadline and
  acts on it without further involvement from the application.
- **Fallback timer**: unless the deadline was missed by more than 120 seconds
  (section 10), the port runs the immediate-shutdown command now
  (`shutdown /s /f /t 0` on Windows, `shutdown -h now` on Linux and macOS). This is
  the moment the fallback either works or does not, and its result must be
  surfaced either way -- see section 10.

### State transitions

- **Idle → Armed (OS scheduled)**: User confirms a scheduling request; OS accepts it.
- **Idle → Armed (fallback timer)**: User confirms a scheduling request; OS fails with `NotPermitted` or `CommandFailed`.
- **Armed → Idle**: User clicks cancel and cancellation succeeds.
- **Armed → Firing**: Countdown reaches `effective_at` and the OS shutdown is in progress.
- **Firing → Idle**: If more than **120 seconds** have elapsed since `effective_at` and the application is still running, the machine plainly did not shut down. The status line displays `"Shutdown did not occur."`, and the error from the fallback command if there was one. The user can then adjust settings and try again.

  The threshold is 120 seconds rather than a tighter figure because a real
  shutdown takes time to tear down services, and the application is normally
  terminated as part of that teardown. In the succeeding case this transition is
  therefore never reached at all; the only thing a tighter threshold would buy is
  a false "did not occur" flashed on screen moments before the machine goes
  down.

### Confirmation dialog

A confirmation dialog precedes every transition from idle to armed. The dialog displays:
- The **requested** time (what the user asked for).
- The **effective** time (what the OS will actually do). This line is shown only if `effective_at` differs from `requested_at`.
- The warning "Open programs will be closed by force. Unsaved work will be lost." It is shown on every platform: Windows forces programs closed (section 7), and `shutdown` on Linux and macOS ends them without asking.
- Two buttons: "Yes" and "No", with "No" as the default.

This allows the user to confirm what will actually happen, not what they typed.

The requested time shown is what the user agrees to. The command is therefore built again when "Yes" is clicked: its delay counts from that moment, not from when the dialog opened. If the time shown has already passed, nothing is scheduled and the message is "Please set a time in the future."

### Window close while armed

If the user closes the window while the application is in armed state, the application asks for confirmation and states:

- On **Windows and Linux**: "The system shutdown is scheduled and will proceed. Close this window? You can cancel the shutdown from a terminal with `shutdown /a` (Windows) or `shutdown -c` (Linux)."
- On **macOS**: "The system shutdown is scheduled and will proceed. Close this window? You can cancel it from a terminal with `kill <PID>`." The port knows this process id -- it spawned the child itself -- so the message names the actual number rather than telling the user to go looking for it.

This warns the user that the shutdown remains scheduled even if the application closes.

The **fallback timer** is the opposite case, because it lives in this window: "The in-app timer stops when this window closes, and the computer will not shut down. Close this window?"

### Visible labels

Every string the interface draws, in one place. The UI tests query the widget
tree by these labels, so they are part of the contract rather than incidental
wording: renaming a button here is a spec change, and a rename made only in the
code turns the test that clicks it red.

| Element | Label |
|---|---|
| Window title | `Shutdown Timer` |
| Duration tab | `Timer Duration` |
| Specific-time tab | `Specific Time` |
| Duration fields | `Hours`, `Minutes`, `Seconds` |
| Duration presets | `15m`, `30m`, `1h` |
| Specific-time prompt | `Select Shutdown Time:` |
| Schedule button | `Schedule Shutdown` |
| Cancel button | `Cancel Shutdown` |
| Confirmation dialog heading | `Confirm Shutdown` |
| Confirmation dialog warning | `Open programs will be closed by force. Unsaved work will be lost.` |
| Confirmation dialog buttons | `Yes`, `No` |
| Close-while-armed buttons | `Close anyway`, `Keep window open` |

All of these carry over from the Python original unchanged, except the
confirmation dialog's warning, which is new, and the close-while-armed dialog, which the original does not have at all -- it closes
without warning while a shutdown stays scheduled.

The status line reads one of the strings given per state above. One of them is
reworded from the original: the firing state reads `Shutting down...` where the
Python version reads `Shutting Down Now...`. Nothing behavioural hangs on it;
it is recorded here so this table can be read as complete.

### Theme and layout

- **Theme**: Catppuccin Mocha dark theme, fixed throughout the UI.
- **Window size**: Fixed 400×400 pixels.
- **Window title**: "Shutdown Timer".
- **Countdown label font size**: 36pt, bold.
- **Status label font size**: 12pt.

Colours from Catppuccin Mocha palette:
- Background: `#1e1e2e` (from Python `styles.py`)
- Text: `#cdd6f4` (from Python `styles.py`)
- Blue (idle countdown): `#89b4fa` (from Python `styles.py`)
- Red (armed countdown): `#f38ba8` (from Python `styles.py`)
- Yellow (fallback countdown): `#f9e2af` (from Python `gui.py:194`, set inline)
- Input fields: `#313244` background (from Python `styles.py`), `#89b4fa` focus border
- Buttons: gradient `#89b4fa` to `#74c7ec` (from Python `styles.py`); disabled: `#45475a` (from Python `styles.py`)
- Cancel button: gradient `#f38ba8` to `#eba0ac` (from Python `styles.py`)

---

## 13. Deviations from the Python original

The following defects in the Python original are corrected in the port:

1. **Range mismatch between UI and core**: The Python UI allows 0–99 hours, 0–59 minutes, 0–59 seconds, expressing up to 359999 seconds, far exceeding the core's 86400-second limit. This produces requests the core rejects. The port constrains the UI so no request can exceed the limit.

2. **Cancellation not verified**: The Python `cancel_shutdown()` returns nothing and never checks whether the cancellation succeeded. The UI unconditionally resets to idle, even when the OS still holds a scheduled shutdown. The port returns a result and the UI only leaves armed state on success.

3. **Countdown shows requested time while OS holds different deadline**: The Python countdown counts down to the number of seconds the user requested, while (on Linux and macOS) the OS is holding a different deadline. The countdown reaches zero and nothing happens, or the machine shuts down before it does. The port computes and displays the effective time, and counts down to it.

4. **macOS rounds the target minute downward**: The Python code computes `dt_target = dt_now + timedelta(seconds=seconds)` and formats it as `%H:%M`. If the result is `09:30:45`, strftime produces `09:30`, which has already passed. The shutdown then occurs roughly 24 hours late. The port rounds up to the next whole minute (`09:31:00`).

5. **macOS has no zero-seconds case**: The Python code formats zero seconds as the current minute, which has already passed, so it schedules the shutdown roughly 24 hours late. The port removes the possibility instead of special-casing it: a zero delay cannot be constructed, so it can never reach a scheduling command, and powering off now goes through the immediate command. Note the Python GUI also refuses zero before calling — the defect is reachable only through the library, which is where the fixtures found it.

6. **macOS cancellation via killall**: The Python code uses `killall shutdown`, which terminates any process named `shutdown`, including ones this application did not start. The port keeps a handle to the specific child process and terminates only that process.

7. **Specific-time arithmetic done on seconds-since-midnight**: The Python GUI computes `secs_now` and `secs_target` as milliseconds-since-start-of-day divided by 1000, then adds `24 * 3600` if needed. This is seconds-since-midnight arithmetic and fails across a DST transition. The port resolves the target as a real local date-time through the time zone, so DST transitions are handled correctly.

8. **In-app fallback promises a shutdown it cannot guarantee**: The Python code starts an in-app timer on *any* OS scheduling failure and calls `trigger_immediate_shutdown()` when it fires, even though the same command just failed. The user sees a generic message about missing privileges, even when the error was validation or a missing command. The port offers fallback only for `NotPermitted` or `CommandFailed`, always shows the actual error text, and warns that the shutdown may fail again.

9. **Tick-accumulated countdown drift**: The Python countdown decrements a counter each tick. It drifts when frames are late and loses time entirely across suspend/resume. The port computes remaining time from a stored deadline instant on each update, staying accurate.

10. **Unsupported platforms handled at runtime**: The Python original defers platform selection to runtime and then does nothing for unsupported platforms, leaving the user believing the shutdown will happen. Recorded behaviour on an unrecognised `os_type` is worse than "does nothing" -- it is *inconsistently* nothing: `schedule_shutdown` logs a warning and returns `False`, while `cancel_shutdown` and `trigger_immediate_shutdown` run no command, emit no log record at all, and return `None`, which is indistinguishable from success. The Rust port selects its platform backend at compile time. An unsupported target is a **build failure** (`compile_error!`), so there is no runtime path left to fail silently in.

11. **The validator's type check does not check types**: `_validate_seconds` rejects anything that is not `int` or `float`, then calls `int()` on what survives. A float is silently truncated -- `3.7` schedules 3 seconds -- and because `bool` is a subclass of `int` in Python, `True` passes the check and schedules 1 second. Both are recorded in the fixtures. In the port the requested delay is an integer number of seconds by type, so neither input can be expressed and the check has nothing to be wrong about.

12. **The `1h` preset schedules 59 minutes**: `set_preset` (`gui.py:136`) calls `self.minutes.setValue(minutes)` with the raw preset value, but the minutes spinner is `setRange(0, 59)` (`gui.py:86`). Qt clamps silently, so `set_preset(60)` leaves 59 in the field and the `1h` button schedules 59 minutes. Nothing reports the change: the spinner shows 59, and a user who does not look reads "1h" off the button they pressed. The port normalises a preset into hours and minutes before storing it, so `1h` is one hour and zero minutes and no field is ever asked to hold a value it cannot. Found by the UI tests, not by reading the source -- the port initially reproduced the defect exactly, for exactly the same reason.

13. **Immediate shutdown on Windows can be blocked**: The Python code runs `shutdown /s /t 0`. Windows only implies `/f` for a time-out greater than 0, so here a program with unsaved work can hold the shutdown up, while a scheduled one closes it. The port adds `/f`, so the in-app timer behaves like the system's own timer.

---

## 14. Log messages

The port logs to stderr. It records exactly these events and no others:

| Level | Event | Content |
|---|---|---|
| INFO | Shutdown scheduled | platform (Windows/Linux/macOS), requested_at, effective_at, the exact argv executed |
| INFO | Cancellation succeeded | the exact argv executed |
| WARN | Fallback timer started | the error kind (NotPermitted/CommandFailed) and the error message |
| WARN | Fallback shutdown skipped | the deadline that was missed |
| ERROR | Scheduling failed | error kind, exit status (if applicable), stderr output |
| ERROR | Cancellation failed | error kind, exit status (if applicable), stderr output, and the message "Machine remains scheduled to shut down" |
| ERROR | Shutdown did not occur | the number of seconds elapsed since `effective_at` |

Countdown ticks are **not** logged. Every log line that reports a command records the argv actually executed, so a log is sufficient to reconstruct what the machine was told to do.

---

## 15. Testability

The implementation must satisfy this architectural constraint to remain testable:

- **Command construction is a pure function** of (platform, requested seconds, current time) that returns the argv and the effective instant. It runs no process, spawns no child, and reads no state outside its arguments. This makes every platform's command construction testable from any platform — the Linux CI machine verifies the Windows and macOS argv correctness too.

- **Command execution is separate** and takes the argv as input.

- **Classifying a failure is also a pure function**, of (exit status, stderr
  bytes), returning the error kind. The heuristic described in section 8 is
  therefore testable directly against recorded failure output, on any platform,
  without provoking a real permission error.

- **Consequence**: The test suite never shuts down a machine. A test can place a fake `shutdown` executable earlier on `PATH` to verify the execution path end to end, and mock or stub platform-specific functions to test error handling without elevated privilege.

