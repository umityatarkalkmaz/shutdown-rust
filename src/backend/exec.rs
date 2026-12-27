//! The real backend: runs the argv the pure half produced.

use std::ffi::OsString;
use std::io::{Read, Seek};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use super::{
    Armed, CommandError, ErrorKind, Plan, Platform, ShutdownBackend, plan_immediate_fallback,
};

/// Runs commands against the host operating system.
#[derive(Debug, Default)]
pub struct SystemBackend;

/// How long a detached `shutdown` gets to refuse before it counts as pending.
/// A refusal for lack of privilege ends the process within milliseconds.
const REFUSAL_WINDOW: Duration = Duration::from_millis(500);

/// The program to start for the name `program`.
///
/// On Windows this is the full path inside the system directory. For a bare
/// name, the search starts in the folder this application runs from, so a
/// `shutdown.exe` planted next to it (in a downloads folder, say) would be
/// started instead of the real one. Without `system_root` the bare name is all
/// there is. Elsewhere the name is looked up on `PATH` as usual.
fn resolve_program(platform: Platform, program: &str, system_root: Option<OsString>) -> OsString {
    match (platform, system_root) {
        (Platform::Windows, Some(root)) if !root.is_empty() => {
            let mut path = PathBuf::from(root);
            path.push("System32");
            path.push(format!("{program}.exe"));
            path.into_os_string()
        }
        _ => program.into(),
    }
}

/// Builds the `Command` for `argv`, suppressing the console window on
/// Windows (`CommandExt::creation_flags`, no `unsafe` required -- the whole
/// reason this crate can forbid it crate-wide).
fn build_command(argv: &[String]) -> Command {
    let (program, rest) = argv
        .split_first()
        .expect("argv passed to build_command() must have a program name at index 0");

    let mut command = Command::new(resolve_program(
        Platform::HOST,
        program,
        std::env::var_os("SystemRoot"),
    ));
    command.args(rest).stdin(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Equivalent to CREATE_NO_WINDOW: the process has no console to show.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }

    command
}

/// Turns a failed spawn into a `CommandError`, classifying a missing
/// program (`ErrorKind::CommandNotFound`) separately from every other
/// spawn failure (`ErrorKind::CommandFailed`). Shared by `run` and
/// `spawn_detached` so the two paths cannot silently diverge.
fn spawn_error(argv: &[String], e: &std::io::Error) -> CommandError {
    CommandError {
        kind: if e.kind() == std::io::ErrorKind::NotFound {
            ErrorKind::CommandNotFound
        } else {
            ErrorKind::CommandFailed
        },
        argv: argv.to_vec(),
        status: None,
        stderr: e.to_string(),
    }
}

/// Runs `argv` to completion, reporting a missing binary as
/// [`ErrorKind::CommandNotFound`] rather than letting the spawn error escape
/// untyped.
fn run(argv: &[String]) -> Result<Output, CommandError> {
    build_command(argv)
        .output()
        .map_err(|e| spawn_error(argv, &e))
}

/// Runs `argv` and classifies a non-zero exit through [`super::classify`].
fn run_and_classify(platform: Platform, argv: &[String]) -> Result<(), CommandError> {
    let output = run(argv)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(failure(platform, argv, output.status, &output.stderr))
    }
}

/// The error for a command that ran and exited with a non-zero `status`.
fn failure(
    platform: Platform,
    argv: &[String],
    status: std::process::ExitStatus,
    stderr: &[u8],
) -> CommandError {
    let stderr = String::from_utf8_lossy(stderr).into_owned();
    CommandError {
        kind: super::classify(platform, status.code(), &stderr),
        argv: argv.to_vec(),
        status: status.code(),
        stderr,
    }
}

/// Spawns `argv` without waiting for it to end, for the one command on the one
/// platform that never detaches -- see SPEC.md section 7, "Long-lived
/// process". Waiting for the end would block the caller for up to
/// [`crate::schedule::MAX_DELAY_SECONDS`], since that is exactly how long
/// this child stays alive.
///
/// It does wait for [`REFUSAL_WINDOW`]. A successful spawn only means that the
/// program started: without root it prints why and exits at once, and taking
/// that for a scheduled shutdown promises one that never comes.
///
/// Stderr goes to an unnamed temporary file and not to a pipe. The child
/// outlives this application when the window is closed, and writing to a pipe
/// nobody holds any more would kill it.
fn spawn_detached(platform: Platform, argv: &[String]) -> Result<Armed, CommandError> {
    let io_error = |e: std::io::Error| spawn_error(argv, &e);
    let mut stderr_file = tempfile::tempfile().map_err(io_error)?;
    let mut child = build_command(argv)
        .stdout(Stdio::null())
        .stderr(stderr_file.try_clone().map_err(io_error)?)
        .spawn()
        .map_err(io_error)?;

    let started_at = Instant::now();
    while started_at.elapsed() < REFUSAL_WINDOW {
        // An error here leaves the child's fate unknown; keep holding it.
        let Ok(Some(status)) = child.try_wait() else {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        };
        if status.success() {
            break;
        }
        let mut stderr = Vec::new();
        // A stderr that cannot be read back is reported as empty: the exit
        // status alone already says that nothing was scheduled.
        let _ = stderr_file
            .rewind()
            .and_then(|()| stderr_file.read_to_end(&mut stderr));
        return Err(failure(platform, argv, status, &stderr));
    }
    Ok(Armed::holding(child))
}

impl ShutdownBackend for SystemBackend {
    fn platform(&self) -> Platform {
        Platform::HOST
    }

    fn schedule(&mut self, plan: &Plan) -> Result<Armed, CommandError> {
        if self.platform() == Platform::MacOs {
            return spawn_detached(self.platform(), &plan.argv);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_runs_the_program_from_the_system_directory() {
        let resolved = resolve_program(Platform::Windows, "shutdown", Some("C:/Windows".into()));
        let expected: PathBuf = ["C:/Windows", "System32", "shutdown.exe"].iter().collect();
        assert_eq!(resolved, expected.into_os_string());
    }

    #[test]
    fn the_name_is_used_as_is_where_there_is_no_system_directory() {
        for (platform, root) in [
            (Platform::Linux, Some("C:/Windows".into())),
            (Platform::MacOs, None),
            (Platform::Windows, None),
            (Platform::Windows, Some(OsString::new())),
        ] {
            assert_eq!(resolve_program(platform, "shutdown", root), "shutdown");
        }
    }

    /// Only looks at the file. Running it is what no test may ever do.
    #[cfg(windows)]
    #[test]
    fn the_resolved_program_exists_on_this_machine() {
        let program = resolve_program(
            Platform::Windows,
            "shutdown",
            std::env::var_os("SystemRoot"),
        );
        let path = PathBuf::from(program);
        assert!(path.is_absolute() && path.is_file(), "{}", path.display());
    }

    #[cfg(unix)]
    fn shell(script: &str) -> Vec<String> {
        ["/bin/sh", "-c", script].map(String::from).to_vec()
    }

    #[cfg(unix)]
    #[test]
    fn a_detached_command_that_refuses_at_once_is_an_error() {
        let argv = shell("echo 'shutdown: NOT super-user' >&2; exit 1");
        let error = spawn_detached(Platform::MacOs, &argv).expect_err("the child refused");
        assert_eq!(error.kind, ErrorKind::NotPermitted);
        assert_eq!(error.status, Some(1));
        assert!(error.stderr.contains("NOT super-user"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn a_detached_command_that_keeps_running_is_held() {
        let armed = spawn_detached(Platform::MacOs, &shell("exec sleep 60")).expect("still there");
        let mut child = armed
            .into_child()
            .expect("the child is what holds the deadline");
        assert!(child.try_wait().expect("query the child").is_none());
        child.kill().expect("stop the stand-in");
        child.wait().expect("reap the stand-in");
    }
}
