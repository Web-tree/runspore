#!/bin/sh
# Prints which CI jobs a change needs. Unknown files and an unlistable diff run more, never less.
#   ci-changes.sh <base> <head> | ci-changes.sh - (paths on stdin)

set -eu

test=false crates=false install=false actionlint=false build=false

all() {
	test=true crates=true install=true actionlint=true build=true
}

classify() {
	case $1 in
	.github/workflows/ci.yml | scripts/ci-changes.sh)
		all
		;;
	# tests/release.rs reads release.yml.
	.github/workflows/release.yml)
		test=true actionlint=true build=true
		;;
	.github/workflows/release-please.yml)
		actionlint=true build=true
		;;
	.github/workflows/*)
		actionlint=true
		;;
	# Before *.md below: crate READMEs and catalogue pages are compiled or packaged.
	crates/* | Cargo.toml | Cargo.lock | rust-toolchain.toml | .cargo/* | contracts/wit/*)
		test=true crates=true install=true build=true
		;;
	# Read by tests/install.rs.
	install.sh | LICENSE | README.md | spec/release.md)
		test=true install=true
		;;
	# Read by the tests.
	docs/codes/* | docs/validation.md | spec/settings.schema.json | examples/* | \
		conformance/traces/* | release-please-config.json | .release-please-manifest.json)
		test=true
		;;
	# `cargo package` leaves out what git ignores.
	scripts/stage-crates.sh)
		test=true crates=true
		;;
	.gitignore)
		crates=true
		;;
	scripts/*)
		test=true
		;;
	# Read by no job; no workflow runs conformance/js.
	docs/* | spec/* | *.md | renovate.json | .agents/* | .spore/* | conformance/js/*) ;;
	*)
		test=true crates=true install=true build=true
		;;
	esac
}

if [ "${1-}" = - ]; then
	while IFS= read -r file; do
		[ -n "$file" ] && classify "$file"
	done
elif [ $# -eq 2 ] && files=$(
	{ git cat-file -e "$1^{commit}" 2>/dev/null || git fetch -q --depth=1 origin "$1"; } &&
		git diff --name-only --no-renames "$1" "$2"
); then
	set -f
	IFS='
'
	for file in $files; do
		classify "$file"
	done
else
	echo "ci-changes: cannot list the files changed from '${1-}' to '${2-}'; running every job" >&2
	all
fi

printf '%s\n' "test=$test" "crates=$crates" "install=$install" "actionlint=$actionlint" "build=$build"
