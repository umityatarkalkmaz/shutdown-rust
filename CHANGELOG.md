# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
Releases before this file existed are listed on the
[releases page](https://github.com/umityatarkalkmaz/shutdown-rust/releases).

## [Unreleased]

### Fixed

- The in-app timer no longer shuts the computer down hours late, right after it wakes from
  sleep. A deadline missed by more than two minutes is skipped and reported.
- Windows: when a shutdown is already scheduled, the app says so and "Cancel Shutdown" calls
  it off. It used to start a timer of its own, and cancelling that timer read "Ready to
  schedule" while the earlier shutdown was still pending.
- macOS: a refusal for lack of privilege is noticed. The app used to show "System Shutdown
  Scheduled" for a shutdown that never came; now the in-app timer takes over.
- The shutdown happens at the time shown in the confirmation dialog, however long the dialog
  was left open.
- Closing the window during the in-app timer no longer claims that the shutdown will proceed.
- Windows: a program with unsaved work no longer blocks the in-app timer's shutdown. It is
  closed by force, as Windows already does for the shutdowns it schedules itself.
- "Cancel Shutdown" is disabled while the computer is shutting down.

### Security

- Windows: `shutdown.exe` is started from the system directory. A file of that name next to
  the app is no longer picked up.

### Changed

- The confirmation dialog warns that open programs are closed by force and unsaved work is
  lost.
- Building from source needs Rust 1.99.
