//! Entry point: argument handling, then the window.
//!
//! `--version` and `--help` are handled by hand, before the window opens or
//! `env_logger` is even initialised -- two flags do not earn a dependency.

use shutdown_timer::VERSION;

const USAGE: &str = "\
shutdown-timer -- a desktop shutdown timer for Windows, Linux and macOS

Usage:
  shutdown-timer            Open the window.
  shutdown-timer --version  Print the version and exit.
  shutdown-timer --help     Print this message and exit.";

fn main() -> std::process::ExitCode {
    // Matched as a whole rather than scanned flag by flag: the two flags are
    // mutually exclusive and neither takes a value, so anything other than
    // exactly one of them, or nothing at all, is a mistake worth reporting.
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["--version"] => {
            println!("shutdown-timer {VERSION}");
            return std::process::ExitCode::SUCCESS;
        }
        ["--help"] => {
            println!("{USAGE}");
            return std::process::ExitCode::SUCCESS;
        }
        [] => {}
        // Rejected, not ignored. Opening the window anyway would mean a
        // mistyped `--verison` silently arms nothing and looks like it worked,
        // which is the shape of failure this whole port exists to remove -- and
        // it costs a user nothing to be told they typed something the program
        // does not know.
        other => {
            eprintln!(
                "shutdown-timer: unrecognised argument '{}'\n\n{USAGE}",
                other.join(" ")
            );
            return std::process::ExitCode::FAILURE;
        }
    }

    env_logger::init();

    match shutdown_timer::ui::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(err) => {
            log::error!("eframe exited with an error: {err}");
            std::process::ExitCode::FAILURE
        }
    }
}
