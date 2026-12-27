# Code Standards System

This directory makes Claude Code apply one set of coding standards in every project created
from this template, without searching for them, and verifies them with tools where they are
installed. It works the same locally and in Claude Code on the web (cloud sandbox), because
everything is project-level: nothing depends on `~/.claude`.

## Components

| Path | Role |
| --- | --- |
| `CLAUDE.md` (repo root) | Always-loaded project instructions; tells Claude to apply the skill. |
| `.claude/skills/code-standards/SKILL.md` | Core language-agnostic rules and a routing table. |
| `.claude/skills/code-standards/references/<lang>.md` | Per-language standards, loaded on demand. |
| `.claude/hooks/check-file.sh` | PostToolUse hook: formats and lints each written file. |
| `.claude/hooks/session-start.sh` | SessionStart hook (web only): installs project dependencies from lockfiles. |
| `.claude/hooks/ci-check.sh` | CI entry point: runs `check-file.sh` on changed files and fails on findings, unformatted files or non-conventional commits; warns on source changes without tests. |
| `.github/workflows/code-standards.yml` | GitHub Actions: hook tests, then the standards check on changed files. |
| `.claude/hooks/tests/test-hooks.sh` | Regression tests for both hooks (`bash .claude/hooks/tests/test-hooks.sh`). |
| `.claude/settings.json` | Registers both hooks. Contains no permission changes. |

Each rule lives in one place: `CLAUDE.md` holds what applies to every response (language,
corrections, response format), `SKILL.md` the rules for all code, and a reference only what is
specific to its language. When adding a rule, put it in one of them and do not repeat it in
the others.

The rules follow official standards. Each reference links its own; the Core Rules follow:

| Core Rule | Source |
| --- | --- |
| Security | OWASP Cheat Sheets: [Input Validation](https://cheatsheetseries.owasp.org/cheatsheets/Input_Validation_Cheat_Sheet.html), [Query Parameterization](https://cheatsheetseries.owasp.org/cheatsheets/Query_Parameterization_Cheat_Sheet.html), [OS Command Injection](https://cheatsheetseries.owasp.org/cheatsheets/OS_Command_Injection_Defense_Cheat_Sheet.html), [XSS Prevention](https://cheatsheetseries.owasp.org/cheatsheets/Cross_Site_Scripting_Prevention_Cheat_Sheet.html), [Deserialization](https://cheatsheetseries.owasp.org/cheatsheets/Deserialization_Cheat_Sheet.html), [Secrets Management](https://cheatsheetseries.owasp.org/cheatsheets/Secrets_Management_Cheat_Sheet.html), [Error Handling](https://cheatsheetseries.owasp.org/cheatsheets/Error_Handling_Cheat_Sheet.html), [Logging](https://cheatsheetseries.owasp.org/cheatsheets/Logging_Cheat_Sheet.html) |
| HTML | [W3C landmark regions](https://www.w3.org/WAI/ARIA/apg/practices/landmark-regions/), [HTML Standard: `main`](https://html.spec.whatwg.org/multipage/grouping-content.html#the-main-element); our rule is stricter |
| Versioning | [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/), [Semantic Versioning](https://semver.org/), [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) |

The other Core Rules, such as test-first and the Windows target, are this template's own
choices.

## How It Works

1. **At write time (skill)**: Claude sees the skill's description at session start and loads
   `SKILL.md` when it writes or reviews code. The routing table points it to one reference
   file per language (progressive disclosure: only the needed reference enters context).
   References use the same section names (Tooling, Project Layout, Naming, Security
   Specifics, Testing, Checklist) plus a `Verified:` date and version table; a section with
   nothing language-specific is left out.
2. **After write (hook)**: after every `Edit`/`Write`, `check-file.sh` receives the tool input
   as JSON on stdin and:
   - resolves the file path and ignores anything outside `$CLAUDE_PROJECT_DIR`, non-regular
     files and generated/dependency directories (`node_modules`, `vendor`, `target`, ...);
   - picks tools by file extension, preferring project-local binaries (`node_modules/.bin`,
     `vendor/bin`, `.venv/bin`, `.tools/bin`) over `PATH`;
   - runs formatters in place, then linters; package-level analysers (`cargo clippy`,
     `golangci-lint run`, `go vet`, `phpstan`, `dart`/`flutter analyze`) run under a 90 s timeout.
     Gradle-based checks (Android Lint) are too slow for a per-file hook and run only in CI.
3. **Session start (web only)**: when `CLAUDE_CODE_REMOTE=true`, `session-start.sh` finds
   manifests up to three levels deep and installs dependencies project-scoped, only where a
   lockfile is committed: `npm ci` / `pnpm install --frozen-lockfile` /
   `yarn install --immutable`, `composer install`, `uv sync --frozen`, `flutter`/`dart pub get`,
   `go mod download`, `cargo fetch --locked`. Gradle dependencies are not prefetched: the
   download is large and Gradle resolves them on the first build. It runs synchronously (each
   step capped at 240 s) and reports installed, failed and missing toolchains to Claude as
   session context. Locally it does nothing.
4. **In CI**: `.github/workflows/code-standards.yml` runs on pull requests and pushes to
   `main`. It sets up only the toolchains whose markers exist: Node LTS; uv; PHP from
   `.php-version` or `composer.json` (8.5 if neither states one); Go from `go.mod`, plus a
   pinned golangci-lint when a `.golangci.*` config exists; Flutter stable; Java 17 and a
   signature-verified, pinned ktlint when `gradlew` exists. Rust, Composer and shellcheck come
   with the runner. It installs dependencies with `session-start.sh`, then `ci-check.sh` runs
   `check-file.sh` on every changed file. Lint findings fail the job; so does any file a
   formatter changes, because it was committed unformatted. Android projects also run
   `./gradlew lint`. On a pull request or push, every non-merge commit by a person must have
   a Conventional Commit subject (bots are skipped), and a warning is shown when source files
   changed without any test change. Missing tools are reported as warnings. This also covers changes made by
   hand or through Bash, which the PostToolUse hook never sees. Actions are pinned to commit
   SHAs; update them deliberately.
5. **Feedback**:
   - clean: exit 0, silent;
   - lint findings: exit 2, findings on stderr (first 60 lines) are shown to Claude, which
     fixes them;
   - missing tool: exit 0 with a JSON `systemMessage` (shown to you) and `additionalContext`
     (shown to Claude). Each missing tool is reported once per session.

| Extension | Formatter | Linters |
| --- | --- | --- |
| `.php` | php-cs-fixer (project config or `@PER-CS`) | `php -l`, phpstan (if `phpstan.neon*` exists) |
| `.js .mjs .cjs .jsx .ts .mts .cts .tsx` (incl. React Native / Expo) | prettier | eslint `--max-warnings=0` (if `eslint.config.*` exists, project-local only) |
| `.css` | prettier | none |
| `.rs` | rustfmt (edition from `Cargo.toml`) | `cargo clippy -- -D warnings` |
| `.go` | `golangci-lint fmt` (if configured) or gofmt | `go vet`, golangci-lint (if `.golangci.*` exists) |
| `.py .pyi` | `ruff format` | `ruff check` |
| `.dart` | `dart format` | `flutter analyze` (Flutter packages) or `dart analyze --fatal-infos`, after `pub get` |
| `.kt .kts` | `ktlint --format` | ktlint (rules and code style from `.editorconfig`) |
| `.html .htm` | none | structure check: `<body>`, or a single root `<div id>` in it, holds only `<header>`, `<main>`, `<aside>`, `<footer>` (plus `<script>`, `<template>`, `<dialog>`) |
| `.sh .bash` | none | shellcheck |

## Limits

- **PostToolUse cannot block**: the file is already written when the hook runs. The hook
  can only report back so Claude fixes the file.
- **Bash edits are not checked in the session**: the hook fires on the `Edit` and `Write`
  tools only. A file changed through `sed`, a heredoc or a code generator is verified only
  later, by the CI workflow; the skill tells Claude to use Edit/Write for file changes.
- **Web sandbox tools**: `session-start.sh` installs project dependencies, which covers tools
  declared as dev dependencies (prettier, eslint, ruff, php-cs-fixer, phpstan). Language
  toolchains themselves (PHP, Go, Rust, Flutter/Dart) must exist in the environment image or
  setup script; when one is missing, the hooks only warn and Claude applies the reference
  Checklist manually. Synchronous install delays the first response of a session.
- **Project-local binaries run as project code**: the hook executes tools from
  `node_modules/.bin`, `vendor/bin` and `.venv/bin`. Only use it in repositories you trust,
  the same as running `npm test`.
- **Requirements**: bash 4.4+ and `jq` or `python3` (to read the hook input). Without
  either, the hook reports that and skips checks. `ci-check.sh` needs `jq` (preinstalled on
  GitHub-hosted runners).
- **Skill invocation** depends on Claude matching the skill description; `CLAUDE.md`
  instructs Claude to always apply it.

## Add a New Language

Three changes, in this order:

1. **Reference file**: create `.claude/skills/code-standards/references/<lang>.md` with a
   `Verified: YYYY-MM-DD` line, a version/source table, and these sections in this order:
   `## Tooling`, `## Project Layout`, `## Naming`, `## Security Specifics`, `## Testing`,
   `## Checklist`. Leave out a section that would only repeat the core rules. Verify versions
   against official sources, not memory.
2. **Routing entry**: add one row to the Routing Table in `SKILL.md` (project marker, file
   extensions, link to the reference). Mention the language in the skill `description` if it
   should trigger the skill on its own.
3. **Hook case**: in `.claude/hooks/check-file.sh`, add a `check_<lang>()` function
   (formatter via `run_step format`, linters via `run_step lint` or `run_step heavy`,
   `warn_missing_tool` when a tool is absent) and one line in the extension `case` in `main`.
   Pass absolute file paths only; never build command strings.

Then update the extension table above and add a `test_<lang>()` case to
`.claude/hooks/tests/test-hooks.sh` (it reports SKIP when the tool is not installed).
Run the suite after any hook change: `bash .claude/hooks/tests/test-hooks.sh`.

## Update the Standards

When a tool or standard releases a new major version, update the reference's version table,
`Verified:` date and any changed config snippets, and adjust the hook if command-line flags
changed. Record the change in the template's `CHANGELOG.md`.

## Sync Updates into an Existing Project

Projects created from a GitHub template have unrelated histories, so copy the standards
paths instead of merging:

```bash
git remote add standards https://github.com/umityatarkalkmaz/code-standards.git
git fetch standards main
git checkout standards/main -- \
  .claude/skills/code-standards \
  .claude/hooks \
  .github/workflows/code-standards.yml \
  .claude/STANDARDS.md
git remote remove standards
```

- `.claude/settings.json`: merge the `SessionStart` and `PostToolUse` hook entries by hand if the project has its
  own settings; do not overwrite them.
- `CLAUDE.md`: compare with the template and merge the shared sections by hand; keep the
  project's `Project-Specific Notes`.
- `.gitattributes` and `.gitignore`: merge the template's entries by hand if the project has
  its own.
- Review the diff (`git diff --staged`), then commit:
  `chore(standards): sync code-standards from template`.
