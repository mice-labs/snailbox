#!/usr/bin/env sh
# Commits go through git commit in throwaway repos whose core.hooksPath runs
# check-rust-fmt.sh, so the refusal is the real one. cargo is faked only for
# the case that must run none.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
check=$here/check-rust-fmt.sh
scratch=$(mktemp -d "${TMPDIR:-/tmp}/check-rust-fmt.XXXXXX")
trap 'rm -rf "$scratch"' EXIT

fail() {
	echo "FAIL: $*" >&2
	exit 1
}

# new_repo NAME: a throwaway repo with a formatted one-file crate and the
# check wired as its pre-commit hook.
new_repo() {
	repo=$scratch/$1
	mkdir -p "$repo/src"
	# Separate git dir and empty template: the sandbox refuses writes inside a
	# directory named .git and into git's hook templates.
	git init -q -b main --template= --separate-git-dir="$repo.gd" "$repo"
	git -C "$repo" config user.name test
	git -C "$repo" config user.email test@example.invalid
	git -C "$repo" config commit.gpgsign false
	git -C "$repo" config hook.commitstyle.enabled false
	git -C "$repo" config hook.committrailers.enabled false
	git -C "$repo" config hook.commitlint.enabled false
	printf '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n' >"$repo/Cargo.toml"
	printf 'fn main() {\n    println!("hi");\n}\n' >"$repo/src/main.rs"
	mkdir -p "$repo/hooks"
	printf '#!/bin/sh\nexec sh "%s"\n' "$check" >"$repo/hooks/pre-commit"
	chmod +x "$repo/hooks/pre-commit"
	git -C "$repo" config core.hooksPath "$repo/hooks"
	git -C "$repo" add -A
	git -C "$repo" commit -qm 'fixture: start'
}

commit() {
	git -C "$repo" commit -qm "$1"
}

head_of() {
	git -C "$repo" rev-parse HEAD
}

# 1. An unformatted staged .rs file is refused, and cargo fmt's diff is printed.
new_repo unformatted
printf 'fn main(){println!("hi");}\n' >"$repo/src/main.rs"
git -C "$repo" add src/main.rs
before=$(head_of)
if out=$(commit 'unformatted' 2>&1); then
	fail "commit of unformatted .rs was accepted"
fi
[ "$(head_of)" = "$before" ] || fail "refused commit still moved HEAD"
case $out in
*"Diff in"*) ;;
*) fail "refusal did not print cargo fmt's diff: $out" ;;
esac

# 2. A formatted staged .rs file is accepted.
new_repo formatted
printf 'fn main() {\n    println!("bye");\n}\n' >"$repo/src/main.rs"
git -C "$repo" add src/main.rs
commit 'formatted' >/dev/null 2>&1 || fail "commit of formatted .rs was refused"

# 3. A commit staging no .rs file runs no cargo, even with an unformatted .rs
#    left unstaged in the tree.
new_repo no-rs
printf 'fn main(){println!("hi");}\n' >"$repo/src/main.rs"
printf 'notes\n' >"$repo/NOTES.md"
git -C "$repo" add NOTES.md
calls=$scratch/cargo-calls
mkdir -p "$scratch/fakebin"
printf '#!/bin/sh\necho "$*" >>"%s"\nexit 0\n' "$calls" >"$scratch/fakebin/cargo"
chmod +x "$scratch/fakebin/cargo"
PATH="$scratch/fakebin:$PATH" commit 'docs only' >/dev/null 2>&1 || fail "commit with no .rs was refused"
[ ! -s "$calls" ] || fail "cargo ran for a commit with no .rs: $(cat "$calls")"

echo "check-rust-fmt: ok"
