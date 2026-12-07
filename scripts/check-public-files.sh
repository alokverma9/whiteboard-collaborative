#!/usr/bin/env bash
set -euo pipefail

# Fails if any tracked or staged file matches local-only/forbidden paths from AGENTS.md.
files=$(
  {
    git ls-files
    git diff --cached --name-only --diff-filter=ACMR
  } | sort -u
)

if [[ -z "${files}" ]]; then
  exit 0
fi

failed=0

while IFS= read -r file; do
  [[ -z "${file}" ]] && continue

  case "${file}" in
    AGENTS.md|HUMAN_APPROVAL.md|TASKS.md|TRACK.md|CLAUDE.md)
      echo "ERROR: Forbidden local-only governance file tracked/staged: ${file}" >&2
      failed=1
      ;;
    .agent/*|.claude/*|.agents/*|.cursor/*)
      echo "ERROR: Forbidden local agent directory file tracked/staged: ${file}" >&2
      failed=1
      ;;
    .env.example)
      ;;
    .env|.env.*|*/.env|*/.env.*)
      echo "ERROR: Forbidden environment file tracked/staged: ${file}" >&2
      failed=1
      ;;
    target/*|*/target/*|node_modules/*|*/node_modules/*|dist/*|*/dist/*|coverage/*|*/coverage/*|.data/*|*/.data/*)
      echo "ERROR: Forbidden build/data artifact tracked/staged: ${file}" >&2
      failed=1
      ;;
    *.log|*.pem|*.key|*.sqlite|*.sqlite3|.DS_Store|*/.DS_Store|playwright-report/*|test-results/*|flamegraph*.svg|*.heapprofile)
      echo "ERROR: Forbidden secret/log/artifact file tracked/staged: ${file}" >&2
      failed=1
      ;;
  esac
done <<< "${files}"

if [[ "${failed}" -ne 0 ]]; then
  exit 1
fi

echo "check-public-files: OK"
