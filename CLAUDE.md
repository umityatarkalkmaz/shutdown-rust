# Project Instructions

## Language

- Reply to the user in Turkish.
- Everything written to the repository is English: identifiers, comments, docs, commit messages, branch names. The exceptions are user-facing strings, which follow the `code-standards` skill, and anything the user explicitly asks for in another language.

## Standards

- Apply the `code-standards` skill whenever you write, edit or review code. It holds every coding rule, including security and test-first.

## Correctness

- If code, requirements or instructions are wrong, incomplete or contradictory, say so clearly with the reason. Do not silently comply or soften the correction.
- The standards of the language and the industry are the baseline; a method the user suggests is a starting point, not law. Before implementing a choice of method, library or architecture, check current official sources. If something is clearly better, propose it with the reason and trade-off and let the user decide; otherwise just proceed. Never propose weakening the skill's security rules.

## Response Format

- When a task is done, summarize it in at most 5 lines: what changed, which files, anything left open. Do not narrate the changes; the diff is visible.
- Errors and risks do not count toward that limit: state each one in full, with the reason.
- Leave out unrequested features and "next steps" lists.
- Ask questions only when a decision is required, at the very start of the response.
- Always use language-tagged code blocks.

## Project-Specific Notes

- Target user language: English. This is a desktop application; the README is in Turkish.
- Stack: Rust (edition 2024, toolchain pinned in `rust-toolchain.toml`), egui/eframe.
- Commands: `cargo fmt --all`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.
- `docs/SPEC.md` is the behaviour contract. Change it together with the code and the tests.
- **Never run a real `shutdown`, not even in a test.** Use the fake backend in `tests/common`,
  or a fake `shutdown` as the only entry on `PATH` (Unix). On Windows a program name resolves
  to the real `shutdown.exe` whatever `PATH` says, so no test may execute a command there.
- A push to `main` that touches more than Markdown publishes a release
  (`.github/workflows/release.yml`).
