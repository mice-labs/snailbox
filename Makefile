.PHONY: check proto proto-check

# proto regenerates snailbox-proto's committed client and server code from its .proto; it needs
# protoc, found through PROTOC or else on the PATH. Building the workspace needs no protoc.
proto:
	cargo run -p snailbox-proto-codegen

# proto-check fails when the committed generated code differs from what the .proto generates. It
# needs protoc like proto does, and writes only under .tmp/. check runs the same comparison, in
# snailbox-proto-codegen's tests, only where PROTOC_VERSION is set (CI sets it beside its pinned
# protoc); with it unset those tests skip where CI is unset, so check passes without protoc on a
# developer machine, and fail where CI is set, so the workflow cannot skip them.
proto-check:
	cargo run -p snailbox-proto-codegen -- --check

# check runs the Rust formatter check, the linter (warnings fail it) and the tests over every
# workspace member, then the tracked Markdown checks: ADR naming and status, relative links, and
# whitespace errors against HEAD. Relative links are found only in the inline `[text](path)` form.
check:
	cargo fmt --all --check
	cargo clippy --workspace --all-targets -- -D warnings
	cargo test --workspace
	@fail=0; \
	for f in docs/adr/*.md; do \
		[ -e "$$f" ] || continue; \
		case "$$(basename "$$f")" in \
			[0-9][0-9][0-9][0-9]-*.md) ;; \
			*) echo "$$f: not named NNNN-<slug>.md"; fail=1 ;; \
		esac; \
		awk 'NR==1 && $$0!="---"{exit 1} NR>1 && $$0=="---"{exit 1} /^status:/{found=1; exit} END{exit !found}' "$$f" \
			|| { echo "$$f: no status: line in frontmatter"; fail=1; }; \
	done; \
	dups=$$(ls docs/adr 2>/dev/null | sed -n 's/^\([0-9]\{4\}\)-.*\.md$$/\1/p' | sort | uniq -d); \
	[ -z "$$dups" ] || { echo "docs/adr: duplicate ADR number(s): $$dups"; fail=1; }; \
	for f in $$(git ls-files '*.md'); do \
		for l in $$(command grep -o '\]([^)#[:space:]]*' "$$f" | sed 's/^\](//' | command grep -vE '^([a-z][a-z0-9+.-]*:|$$)'); do \
			[ -e "$$(dirname "$$f")/$$l" ] || { echo "$$f: broken link: $$l"; fail=1; }; \
		done; \
	done; \
	git diff --check HEAD || fail=1; \
	exit $$fail
