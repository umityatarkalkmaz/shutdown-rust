#!/usr/bin/env bash
# CI entry point: runs check-file.sh on every changed file, exactly as Claude Code does
# after Edit/Write, then fails if any formatter changed a file (code was committed
# unformatted) or any linter reported findings. With a base commit it also fails on
# commits that are not Conventional Commits and warns when source changed without tests.
#
# Usage: ci-check.sh [base-commit]
#   With a base commit, checks files changed between it and HEAD; without one, checks
#   every tracked file.
set -euo pipefail
IFS=$'\n\t'

HOOKS_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
readonly HOOKS_DIR
REPO_ROOT="$(git -C "$HOOKS_DIR" rev-parse --show-toplevel)"
readonly REPO_ROOT

base="${1:-}"
if [[ -n "$base" && ! "$base" =~ ^[0-9a-f]{7,64}$ ]]; then
  printf 'ci-check: base must be a commit SHA, got: %s\n' "$base" >&2
  exit 1
fi
# An all-zero SHA is what GitHub sends for a newly created branch.
[[ "$base" =~ ^0+$ ]] && base=""

session_id="ci-${GITHUB_RUN_ID:-local}"
[[ "$session_id" =~ ^[A-Za-z0-9_-]{1,128}$ ]] || session_id="ci-local"

list_files() {
  if [[ -n "$base" ]]; then
    git -C "$REPO_ROOT" diff -z --name-only --diff-filter=ACMR "$base" HEAD --
  else
    git -C "$REPO_ROOT" ls-files -z
  fi
}

checked=0
findings=0
checked_paths=()

while IFS= read -r -d '' rel_path; do
  file="${REPO_ROOT}/${rel_path}"
  [[ -f "$file" && ! -L "$file" ]] || continue
  checked=$((checked + 1))
  checked_paths+=("$rel_path")

  input="$(jq -n --arg session_id "$session_id" --arg file_path "$file" \
    '{session_id: $session_id, tool_name: "Write", tool_input: {file_path: $file_path}}')"
  status=0
  stdout="$(CLAUDE_PROJECT_DIR="$REPO_ROOT" bash "${HOOKS_DIR}/check-file.sh" \
    <<<"$input" 2>"${RUNNER_TEMP:-/tmp}/ci-check-stderr")" || status=$?

  if ((status == 2)); then
    findings=$((findings + 1))
    printf '::group::Findings in %s\n' "$rel_path"
    cat "${RUNNER_TEMP:-/tmp}/ci-check-stderr"
    printf '::endgroup::\n'
    printf '::error file=%s::code-standards lint findings\n' "$rel_path"
  elif ((status != 0)); then
    findings=$((findings + 1))
    printf '::error file=%s::check-file.sh failed with exit %d\n' "$rel_path" "$status"
    cat "${RUNNER_TEMP:-/tmp}/ci-check-stderr"
  elif [[ -n "$stdout" ]]; then
    message="$(jq -r '.systemMessage // empty' <<<"$stdout" 2>/dev/null || true)"
    [[ -z "$message" ]] || printf '::warning::%s\n' "$message"
  fi
done < <(list_files)

rm -f -- "${RUNNER_TEMP:-/tmp}/ci-check-stderr"

# Only checked files count: dependency installs may legitimately touch lockfiles.
unformatted=0
if ((checked > 0)) && ! git -C "$REPO_ROOT" diff --quiet -- "${checked_paths[@]}"; then
  unformatted=1
  printf '::group::Formatter changes (files committed unformatted)\n'
  git -C "$REPO_ROOT" --no-pager diff --stat -- "${checked_paths[@]}"
  git -C "$REPO_ROOT" --no-pager diff -- "${checked_paths[@]}"
  printf '::endgroup::\n'
  printf '::error::Some files are not formatted. Run the formatters locally and commit the result.\n'
fi

# ---------------------------------------------------------------- process checks
# These need a base commit: they look at the commits and files of this change only.

readonly COMMIT_PATTERN='^(build|chore|ci|docs|feat|fix|perf|refactor|revert|style|test)(\([a-z0-9._/-]+\))?!?: [^ ].*'

# Conventional Commits: every non-merge commit by a person needs a conventional subject.
check_commit_messages() {
  local bad=0 sha email subject
  while IFS=$'\t' read -r sha email subject; do
    [[ -n "$sha" ]] || continue
    [[ "$email" == *"[bot]"* ]] && continue
    if [[ ! "$subject" =~ $COMMIT_PATTERN ]]; then
      bad=$((bad + 1))
      printf '::error::Commit %s is not a Conventional Commit: %s\n' "${sha:0:7}" "$subject"
    fi
  done < <(git -C "$REPO_ROOT" log --no-merges --format='%H%x09%ae%x09%s' "${base}..HEAD")
  ((bad == 0))
}

is_test_path() {
  local path="$1" name
  name="${path##*/}"
  case "/${path}" in
    */test/* | */tests/* | */__tests__/* | */spec/* | */androidTest/* | */integration_test/*)
      return 0
      ;;
  esac
  case "$name" in
    *_test.go | *.test.* | *.spec.* | test_*.py | *_test.py | *_test.dart | *Test.kt | *Tests.kt \
      | *Test.php)
      return 0
      ;;
  esac
  return 1
}

is_source_path() {
  local path="$1"
  case "/${path}" in
    */.claude/* | */.github/* | *.config.* | *.gradle.kts | */build.rs) return 1 ;;
  esac
  case "$path" in
    *.php | *.js | *.mjs | *.cjs | *.jsx | *.ts | *.mts | *.cts | *.tsx | *.rs | *.go | *.py \
      | *.dart | *.kt) return 0 ;;
  esac
  return 1
}

# Test-first: warn (never fail) when source files changed but no test did. Rust keeps unit
# tests in the source file, so a changed .rs file that adds a #[test] counts as a test change.
warn_missing_tests() {
  local path source_changed=0 test_changed=0
  for path in "${checked_paths[@]}"; do
    if is_test_path "$path"; then
      test_changed=1
    elif is_source_path "$path"; then
      source_changed=1
      if [[ "$path" == *.rs ]] && grep -qE '^\+.*#\[(tokio::)?test\]' \
        < <(git -C "$REPO_ROOT" diff "$base" HEAD -- "$path"); then
        test_changed=1
      fi
    fi
  done
  if ((source_changed == 1 && test_changed == 0)); then
    printf '::warning::Source files changed without any test change (test-first rule).\n'
  fi
}

commits_ok=1
if [[ -n "$base" ]]; then
  check_commit_messages || commits_ok=0
  ((checked == 0)) || warn_missing_tests
fi

printf 'ci-check: %d files checked, %d with findings, formatting %s, commits %s\n' \
  "$checked" "$findings" "$([[ $unformatted -eq 0 ]] && echo clean || echo changed)" \
  "$([[ $commits_ok -eq 1 ]] && echo ok || echo invalid)"
((findings == 0 && unformatted == 0 && commits_ok == 1))
