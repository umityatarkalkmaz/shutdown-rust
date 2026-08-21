//! The real backend: runs the argv the pure half produced.

use std::process::{Command, Output, Stdio};

use super::{
    Armed, CommandError, ErrorKind, Plan, Platform, ShutdownBackend, plan_immediate_fallback,
};

/// Runs commands against the host operating system.
#[derive(Debug, Default)]
pub struct SystemBackend;

/// Builds the `Command` for `argv`, suppressing the console window on
/// Windows (`CommandExt::creation_flags`, no `unsafe` required -- the whole
/// reason this crate can forbid it crate-wide).
fn build_command(argv: &[String]) -> Command {
    let (program, args) = argv
        .split_first()
        .expect("argv passed to build_command() must have a program name at index 0");

    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Equivalent to CREATE_NO_WINDOW: the process has no console to show.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }

    command
}

/// Runs `argv` to completion, reporting a missing binary as
/// [`ErrorKind::CommandNotFound`] rather than letting the spawn error escape
/// untyped.
fn run(argv: &[String]) -> Result<Output, CommandError> {
    build_command(argv).output().map_err(|e| CommandError {
        kind: if e.kind() == std::io::ErrorKind::NotFound {
            ErrorKind::CommandNotFound
        } else {
            // Any other spawn failure (e.g. the binary exists but is not
            // executable) is not a case the spec distinguishes, so it is
            // reported the same way as a command that ran and failed.
            ErrorKind::CommandFailed
        },
        argv: argv.to_vec(),
        status: None,
        stderr: e.to_string(),
    })
}

/// Runs `argv` and classifies a non-zero exit through [`super::classify`].
fn run_and_classify(platform: Platform, argv: &[String]) -> Result<(), CommandError> {
    let output = run(argv)?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let kind = super::classify(platform, output.status.code(), &stderr);
        Err(CommandError {
            kind,
            argv: argv.to_vec(),
            status: output.status.code(),
            stderr,
        })
    }
}

/// Spawns `argv` without waiting for it, for the one command on the one
/// platform that never detaches -- see SPEC.md section 7, "Long-lived
/// process". Waiting here would block the caller for up to
/// [`crate::schedule::MAX_DELAY_SECONDS`], since that is exactly how long
/// this child stays alive.
fn spawn_detached(argv: &[String]) -> Result<Armed, CommandError> {
    build_command(argv)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(Armed::holding)
        .map_err(|e| CommandError {
            kind: if e.kind() == std::io::ErrorKind::NotFound {
                ErrorKind::CommandNotFound
            } else {
                ErrorKind::CommandFailed
            },
            argv: argv.to_vec(),
            status: None,
            stderr: e.to_string(),
        })
}

impl ShutdownBackend for SystemBackend {
    fn platform(&self) -> Platform {
        Platform::HOST
    }

    fn schedule(&mut self, plan: &Plan) -> Result<Armed, CommandError> {
        if self.platform() == Platform::MacOs {
            return spawn_detached(&plan.argv);
        }
        run_and_classify(self.platform(), &plan.argv)?;
        Ok(Armed::os_held())
    }

    fn cancel(&mut self, armed: Armed) -> Result<(), CommandError> {
        // On macOS the pending shutdown is a live child process; cancelling
        // means terminating that specific process, not running a command --
        // see SPEC.md section 7's "Cancel" entry for macOS.
        if let Some(mut child) = armed.into_child() {
            child.kill().map_err(|e| CommandError {
                kind: ErrorKind::CommandFailed,
                argv: vec![format!("kill {}", child.id())],
                status: None,
                stderr: e.to_string(),
            })?;
            let _ = child.wait();
            return Ok(());
        }

        let argv = super::plan_cancel(self.platform()).expect(
            "plan_cancel() has no command only for macOS, whose Armed always holds a child",
        );
        run_and_classify(self.platform(), &argv)
    }

    fn immediate(&mut self) -> Result<(), CommandError> {
        let platform = self.platform();
        let argv = super::plan_immediate(platform);
        let first_error = match run_and_classify(platform, &argv) {
            Ok(()) => return Ok(()),
            Err(error) => error,
        };

        // Only macOS offers a second route; everywhere else the first
        // command's failure is the whole story.
        let Some(fallback_argv) = plan_immediate_fallback(platform) else {
            return Err(first_error);
        };

        match run_and_classify(platform, &fallback_argv) {
            // The second route worked, so the machine is going down. However
            // loudly the first command failed, the operation succeeded, and
            // returning the first error here would tell the user their machine
            // is still running seconds before it powers off.
            Ok(()) => {
                log::warn!(
                    "'{}' failed ({first_error}); '{}' succeeded instead",
                    argv.join(" "),
                    fallback_argv.join(" ")
                );
                Ok(())
            }
            // Both routes failed. The user is shown the first command's error,
            // because that is the one that explains why the machine is still
            // running -- but the second's is logged rather than dropped. A
            // failure nobody records is the defect this port exists to remove.
            Err(second_error) => {
                log::error!(
                    "second route '{}' also failed: {second_error}",
                    fallback_argv.join(" ")
                );
                Err(first_error)
            }
        }
    }
}
