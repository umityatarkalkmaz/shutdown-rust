# Go Standards

Verified: 2026-10-12

| Item | Version | Source |
| --- | --- | --- |
| Go | 1.27 (1.27.2) | https://go.dev/doc/devel/release |
| gofmt / goimports | bundled / `golang.org/x/tools` | https://pkg.go.dev/cmd/gofmt |
| golangci-lint | v2.16 (config `version: "2"`; the template CI pins v2.16.0) | https://golangci-lint.run/docs/configuration/ |
| Naming and idioms | Effective Go, Go Code Review Comments | https://go.dev/doc/effective_go, https://go.dev/wiki/CodeReviewComments |
| Module layout | official guide | https://go.dev/doc/modules/layout |

## Tooling

- Go-based dev tools are tracked per module with the `tool` directive (Go 1.24+):
  `go get -tool golang.org/x/tools/cmd/goimports`, run with `go tool goimports`.
- golangci-lint is installed as a pinned binary per its docs (it recommends against
  `go install`/`go tool` for itself). Pin the version in CI and in the project's scripts.
- `.golangci.yml`:

```yaml
version: "2"

linters:
  default: standard
  enable:
    - bodyclose
    - errname
    - errorlint
    - gosec
    - misspell
    - nilerr
    - revive
    - sqlclosecheck
    - unconvert

formatters:
  enable:
    - gofmt
    - goimports
```

## Project Layout

Follow the official module layout guide (table above), not
`github.com/golang-standards/project-layout`, which the Go team does not endorse:

- A module that is a single command keeps `main.go` at its root. Servers, and repositories with
  several commands or with importable packages, keep commands in `cmd/<app>/main.go`. `main`
  stays thin: config, wiring, run.
- Put code in `internal/` unless there is a real external consumer.
- No `pkg/`, `src/` or `utils/` catch-all directories; name packages by what they provide.
- One module per repository unless there is a strong reason for more.

## Security Specifics

- Wrap errors with `%w` and context; the mapping to a public error code happens at the handler.
- SQL via `database/sql` placeholders; processes via `exec.CommandContext(ctx, name, args...)`.
- Confine file access with `os.OpenRoot(root)` / `os.Root` (Go 1.24+), or `filepath.Clean` +
  `filepath.Rel`; `filepath.IsLocal` for relative names.
- HTML via `html/template`.
- HTTP servers set `ReadHeaderTimeout`, `ReadTimeout`, `WriteTimeout`; bodies limited with
  `http.MaxBytesReader`.
- Tokens from `crypto/rand`.

## Checklist

- [ ] `go test -race ./...` passes.
