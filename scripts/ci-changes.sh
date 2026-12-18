#!/bin/sh
# Says which CI jobs a change needs, from the files it changes, as GITHUB_OUTPUT lines:
#
#   test        cargo test --workspace and shellcheck (ci.yml)
#   crates      the published crates package and build alone (ci.yml)
#   install     install.sh against signed archives on macOS (ci.yml)
#   actionlint  the workflows lint (ci.yml)
#   build       the four release archives of a push to main (release.yml)
#
# A file this script does not name needs every job but actionlint, so a new kind of
# file runs too much rather than too little; and when the changed files cannot be
# listed, every job runs. A job a change does not need is skipped, and a skipped job
# passes a required check.
#
#   ci-changes.sh <base> <head>   the files changed from <base> to <head>
#   ci-changes.sh -               the files named on stdin, one a line

set -eu

test=false crates=false install=false actionlint=false build=false

all() {
	test=true crates=true install=true actionlint=true build=true
}

classify() {
	case $1 in
	# This script and the workflow that runs it: check everything.
	.github/workflows/ci.yml | scripts/ci-changes.sh)
		all
		;;
	# tests/release.rs reads release.yml; a push to main builds with it.
	.github/workflows/release.yml)
		test=true actionlint=true build=true
		;;
	.github/workflows/release-please.yml)
		actionlint=true build=true
		;;
	.github/workflows/*)
		actionlint=true
		;;
	# Rust sources (crate READMEs and catalogue pages included), manifests, the
	# toolchain and the WIT contracts.
	crates/* | Cargo.toml | Cargo.lock | rust-toolchain.toml | .cargo/* | contracts/wit/*)
		test=true crates=true install=true build=true
		;;
	# Read by tests/install.rs, which install-macos runs.
	install.sh | LICENSE | README.md | spec/release.md)
		test=true install=true
		;;
	# Read by the tests: the diagnostics pages and guide, the settings schema, the
	# examples, the golden traces, the release config; scripts are shellchecked.
	docs/codes/* | docs/validation.md | spec/settings.schema.json | examples/* | \
		conformance/traces/* | release-please-config.json | .release-please-manifest.json)
		test=true
		;;
	# `cargo package` leaves out what git ignores, and the crates job checks the
	# staged components are ignored.
	scripts/stage-crates.sh)
		test=true crates=true
		;;
	.gitignore)
		crates=true
		;;
	scripts/*)
		test=true
		;;
	# Read by no job: the other docs and specs, notes for people and agents, bot
	# config, and the JS conformance check, which no workflow runs.
	docs/* | spec/* | *.md | renovate.json | .agents/* | .spore/* | conformance/js/*) ;;
	# Anything new.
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
	# One path a line, spaces and all.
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
