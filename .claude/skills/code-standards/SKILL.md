---
name: code-standards
description: Project coding standards for every language in this repository (PHP, JavaScript/TypeScript, React Native/Expo, Rust, Go, Python, Dart/Flutter, Kotlin/Android). Apply before writing, editing, refactoring or reviewing any source file, config file or test, and when scaffolding a project or configuring dependencies, linters or formatters.
---

# Code Standards

These rules are authoritative for this project; the conventions they cover (naming,
formatting, layout, tool setup) need no web search. Choices of method, library or architecture
follow the Correctness section of `CLAUDE.md`. Where a reference is more specific than a Core
Rule, follow the reference. Where both are silent, follow the language's official
formatter/linter defaults and tell the user about the gap.

## Done Means

- The code follows the Core Rules and the reference for its language, and the reference's
  Checklist passes.
- A failing test existed before the implementation. CI warns when source changes without a
  test change.
- Files were changed with Edit/Write, not through Bash, so the PostToolUse hook checked them.
  Its findings are fixed, not suppressed without a stated reason.

## Routing Table

| Project marker | File extensions | Reference |
| --- | --- | --- |
| `composer.json` | `.php` | [references/php.md](references/php.md) |
| `package.json`, `tsconfig.json` | `.js` `.mjs` `.cjs` `.jsx` `.ts` `.mts` `.cts` `.tsx` `.css` | [references/javascript.md](references/javascript.md) |
| `package.json` depending on `expo` or `react-native`, `app.json`, `app.config.ts` | same as above | [references/react-native.md](references/react-native.md) **plus** javascript.md |
| `Cargo.toml` | `.rs` | [references/rust.md](references/rust.md) |
| `go.mod` | `.go` | [references/go.md](references/go.md) |
| `pyproject.toml` | `.py` `.pyi` | [references/python.md](references/python.md) |
| `pubspec.yaml` | `.dart` | [references/dart.md](references/dart.md) |
| `settings.gradle.kts`, `build.gradle.kts` | `.kt` `.kts` | [references/kotlin.md](references/kotlin.md) |

- In a monorepo, the nearest marker above the file decides.
- A new project with no marker yet: create the marker first, as the reference describes.
- A language without a reference: apply the Core Rules and the language's official formatter.

## Core Rules (all languages)

### Security

- Treat every external input as untrusted: HTTP requests, CLI args, env vars, files,
  uploads, IPC, database rows written by users, third-party API responses.
- Validate at the boundary: type, length, range, format, allow-list. Reject; do not "clean up".
- **SQL**: parameterized queries or a query builder only. Never concatenate or interpolate input.
- **Shell**: pass argument arrays to the process API with no shell. Never `eval`, never build
  command strings from input.
- **Paths**: resolve to a canonical absolute path and verify it stays inside the allowed root.
  Reject symlinks that escape it.
- **Output**: context-aware escaping (HTML, attribute, URL, JS). Never render unsanitized user HTML.
- **Deserialization**: never deserialize untrusted data with formats that can execute code.
- **Secrets**: never in code, tests, fixtures, logs or error messages. Load them at runtime from
  a secret store; use env vars where the platform has none. List every variable in
  `.env.example`, keep `.env` gitignored.
- Fail closed: on validation or auth errors deny by default and log without sensitive data.

### Naming

- Follow the language's official naming guide (linked in the reference), for casing and for
  how getters, conversions, constructors, UI components and hooks are named.
- Where the guide leaves it open, a function that performs an action is **Action-Object**:
  `fetchUser`, `validateInput`, `parse_config`.

### Code Shape

- Minimal and clean: no speculative abstraction, no unused parameters, no dead code.

### Legacy Code

- When a task touches outdated code (an unsupported version, or patterns the reference
  replaces), ask once before starting: modernize it first, or make only the requested change
  and leave the rest as is? Record the answer as `Legacy code:` in `CLAUDE.md`; if that line
  exists, follow it instead of asking.

### HTML

- A collapsed `<body>` shows only the page outline, also in templates and components that render
  a full page:

```html
<body>
  <header><nav>...</nav></header>
  <main>...</main>
  <aside>...</aside> <!-- only when needed -->
  <footer>...</footer>
</body>
```

- All page content lives inside `<main>`. A page-level sidebar is the `<aside>` beside it; an
  aside about one article stays with that article.
- `<body>` may also hold `<script>`, modal containers (`<template>`, `<dialog>`) and a
  framework's single root `<div id="...">`, which then holds the outline.

### Target Platform

- Projects target Windows even when developed on Linux, and so do the project's own build and
  run commands. Build paths with the language's path API, never with hardcoded `/` or `\`,
  and get the home directory from the platform API, never from a hardcoded path. Do not assume
  a POSIX shell, case-sensitive file names or LF line endings at runtime. Line endings in the
  repo are fixed by `.gitattributes`.

### Language of Strings

- **Strings the end user sees** (UI text, exported/downloadable output, validation feedback,
  mobile permission texts) use the target user language when the prompt or a
  `Target user language:` line in `CLAUDE.md` states it. Otherwise English.
- **All other strings** are English: thrown errors, logs, test names, assertion messages,
  developer-facing CLI output, object keys, enum values, config keys, CSS classes, env var names.
- Never show an internal error message to the end user; map it via an error code to a separate
  user-facing string.

### Dependencies and Tooling

- Install dependencies and dev tools project-scoped (`node_modules`, `.venv`, `vendor`,
  `.tools`). Never install globally unless it is a genuine system-wide requirement, and then
  say so explicitly.

### Versioning

- Conventional Commits (CI fails on a non-conventional commit subject); Semantic Versioning
  for releases.
- User-visible changes go under `## [Unreleased]` in `CHANGELOG.md`.
