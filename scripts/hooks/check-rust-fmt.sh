#!/usr/bin/env sh
# Pre-commit check: refuses a commit that stages a .rs file while cargo fmt --all --check fails
# for any workspace member. Chained from .beads/hooks/pre-commit, which runs it from the repo top
# level.
set -eu

if [ -z "$(git diff --cached --name-only --diff-filter=ACMR -- '*.rs')" ]; then
	exit 0
fi

if ! cargo fmt --all --check; then
	echo >&2 "check-rust-fmt: staged .rs files are not formatted; run 'cargo fmt' and stage the result"
	exit 1
fi
