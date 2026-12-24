#!/usr/bin/env bash
# Deploy lock (W1.7): refuse Firebase uploads unless a person at a keyboard
# on a clean `main` types the exact project name.
#
# Agents cannot bypass this. `--dry-run` (dry=1) skips the lock.
# Do not touch systemd units from this lock.
#
#   source "$ROOT/scripts/require-deploy-lock.sh"
#   require_deploy_lock "$DRY" "$EXPECTED_NAME" "$ROOT"

require_deploy_lock() {
  local dry="${1:-0}"
  local expected="${2:-}"
  local git_root="${3:-.}"

  if [[ "$dry" == "1" ]]; then
    return 0
  fi

  if [[ -z "$expected" ]]; then
    echo "error: deploy lock: missing expected project/service name" >&2
    return 1
  fi

  local agent_reason=""
  if [[ "${CURSOR_AGENT:-}" == "1" ]]; then
    agent_reason="CURSOR_AGENT=1"
  elif [[ "${CLAUDE_CODE:-}" == "1" ]]; then
    agent_reason="CLAUDE_CODE=1"
  elif [[ -n "${CLAUDECODE:-}" ]]; then
    agent_reason="CLAUDECODE is set"
  elif [[ "${GOTIGIN_AI_AGENT:-}" == "1" ]]; then
    agent_reason="GOTIGIN_AI_AGENT=1"
  fi
  if [[ -n "$agent_reason" ]]; then
    cat >&2 <<EOF
error: deploy lock refused — AI agent session ($agent_reason).

Agents must not upload Hosting.
Owner: run the same script from your own terminal on a clean main,
then type the project name when prompted.
EOF
    return 1
  fi

  if [[ ! -t 0 ]]; then
    cat >&2 <<'EOF'
error: deploy lock refused — stdin is not a terminal.

A person must type the project name at the keyboard.
Pipes, CI, and agent shells cannot approve a deploy.
EOF
    return 1
  fi

  if ! git -C "$git_root" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    echo "error: deploy lock refused — not a git work tree: $git_root" >&2
    return 1
  fi

  local branch
  branch="$(git -C "$git_root" rev-parse --abbrev-ref HEAD 2>/dev/null || true)"
  if [[ "$branch" != "main" ]]; then
    cat >&2 <<EOF
error: deploy lock refused — HEAD is not main (branch=$branch).

Deploy only from a clean main. Merge the pull request first.
EOF
    return 1
  fi

  local dirty
  dirty="$(git -C "$git_root" status --porcelain 2>/dev/null || true)"
  if [[ -n "$dirty" ]]; then
    cat >&2 <<'EOF'
error: deploy lock refused — working tree is dirty.

Commit or stash everything, then deploy from a clean main.
EOF
    return 1
  fi

  local commit
  commit="$(git -C "$git_root" rev-parse --short=12 HEAD)"
  echo "deploy lock: branch=main commit=$commit"
  echo "deploy lock: about to allow → $0 (expected name: $expected)"
  echo -n "Type the exact project/service name to continue: " >&2
  local typed=""
  IFS= read -r typed || true
  if [[ "$typed" != "$expected" ]]; then
    cat >&2 <<EOF
error: deploy lock refused — typed name did not match.

Expected: $expected
Typed:    ${typed:-<empty>}
EOF
    return 1
  fi

  echo "deploy lock: approved for $expected (main @$commit)"
}
