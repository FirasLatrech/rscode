#!/usr/bin/env bash
# Builds and installs "RSCode Firas", a personal build of RSCode that follows upstream (rokartur/rscode) with the fork's
# branches merged in. Steps: fetch upstream and origin, merge into firas/main in the worktree
# ~/Desktop/rscode-wt/firas-main (fork/merge.sh), build when the merged tree changed since the last good build, package
# with fork/product.json as RSCode Firas.app (ad-hoc signed), check it, install it in ~/Applications and push firas/main
# to origin. On a merge conflict it opens an issue on origin labelled sync-conflict (only logs it when the fork has
# issues off) and leaves the installed app alone.
#
# Usage: fork/sync.sh [--dry-run] [--prepare-only] [--base main|<ref>] [--rebuild] [--skip-tests] [--release] [--no-install] [--no-push] [--force]
#   --dry-run     fetch and merge locally only, local branches first (unpushed work too), then put firas/main back
#                 where it was: no build, install, push or issue
#   --prepare-only  prepare VS Code 1.150.0 (and, in the firas-main worktree, the built-in extensions and the
#                 extension host) and stop: no fetch, merge, build, install or push
#   --base        main for upstream/main, or any ref; default the latest upstream release tag (v*, not -insider)
#   --rebuild     reset firas/main to the base and merge fork/setup and every branch again, rerere replaying the
#                 recorded resolutions: when a branch was rewritten, or a merge conflicts with an older merge of the
#                 same branches; the push then replaces origin's firas/main (--force-with-lease)
#   --skip-tests  skip `cargo gc test -p app`
#   --release     after the push, create a GitHub release on origin with the zip
#   --no-install  build and check the app, leave ~/Applications alone
#   --no-push     leave origin's firas/main alone (a failed push only warns: the app is installed by then)
#   --force       build even when the tree was built already
# Env: RSCODE_FIRAS_WORKTREE (default ~/Desktop/rscode-wt/firas-main), RSCODE_FIRAS_STATE (default
# ~/.rscode-firas-build), RSCODE_FIRAS_VSCODE (the VS Code 1.150.0 tree, default <state>/vscode-1.150.0),
# CARGO_TARGET_DIR (used only when the caller sets it).
# Logs: ~/Library/Logs/rscode-firas/sync-<date>.log.
set -euo pipefail

main() {
	# The repo's node 24 and bun 1.4.5 come first, under launchd too: /opt/homebrew/bin may hold an older bun.
	export PATH=$HOME/.nvm/versions/node/v24.19.0/bin:$PATH
	local args="$*"
	local dry_run=0 prepare_only=0 base_arg='' skip_tests=0 release=0 install=1 force=0
	rebuild=0 push=1
	while (($#)); do
		case $1 in
			--dry-run) dry_run=1 ;;
			--prepare-only) prepare_only=1 ;;
			--base) base_arg=$2; shift ;;
			--rebuild) rebuild=1 ;;
			--skip-tests) skip_tests=1 ;;
			--release) release=1 ;;
			--no-install) install=0 ;;
			--no-push) push=0 ;;
			--force) force=1 ;;
			-h | --help) sed -n '2,/^set -euo/p' "$0" | sed '$d; s/^# \{0,1\}//'; exit 0 ;;
			*) echo "sync.sh: unknown option $1" >&2; exit 64 ;;
		esac
		shift
	done

	local fork_dir upstream_repo=rokartur/rscode origin_repo=FirasLatrech/rscode
	fork_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
	wt=${RSCODE_FIRAS_WORKTREE:-$HOME/Desktop/rscode-wt/firas-main}
	state=${RSCODE_FIRAS_STATE:-$HOME/.rscode-firas-build}
	vscode=${RSCODE_FIRAS_VSCODE:-$state/vscode-1.150.0}
	local log_dir=$HOME/Library/Logs/rscode-firas
	mkdir -p "$state" "$log_dir"
	local log
	log=$log_dir/sync-$(date +%Y-%m-%d).log
	# A terminal sees the run and the log keeps it; under launchd only the log.
	if [[ -t 1 ]]; then
		exec > >(tee -a "$log") 2>&1
	else
		exec >>"$log" 2>&1
	fi
	say "start: sync.sh $args (pid $$)"

	take_lock "$state/sync.lock"

	if ((prepare_only)); then
		check_tools
		ensure_vscode
		if [[ -e $wt/.git ]]; then
			cd "$wt"
			link_upstream
			say "build-exthost"
			port/tools/fetch-builtin-extensions
			bun port/tools/build-exthost
		else
			say "no worktree $wt yet: the built-in extensions and the extension host wait for the first sync"
		fi
		say "prepared: $vscode"
		return 0
	fi

	local repo
	repo=$(git -C "$fork_dir" rev-parse --path-format=absolute --git-common-dir)
	git_repo() { git --git-dir="$repo" "$@"; }
	ensure_remote upstream "https://github.com/$upstream_repo.git"
	ensure_remote origin "https://github.com/$origin_repo.git"
	say "fetch origin and upstream"
	# Origin first, upstream last with --force: a tag on both keeps upstream's.
	git_repo fetch --quiet --prune --tags --force origin
	git_repo fetch --quiet --prune --tags --force upstream

	local base
	case $base_arg in
		'') base=$(git_repo tag -l 'v[0-9]*' | grep -E '^v[0-9]+(\.[0-9]+)+$' | sort -V | tail -1) ;;
		main) base=upstream/main ;;
		*) base=$base_arg ;;
	esac
	[[ -n $base ]] || die "no upstream release tag found"
	git_repo rev-parse --verify -q "$base^{commit}" >/dev/null || die "base $base is not a commit"
	say "base: $base ($(git_repo rev-parse --short "$base^{commit}"))"

	ensure_worktree "$base"
	cd "$wt"

	# merge.sh may change while it merges fork/setup: run a copy.
	local merge_script=$state/merge.sh report=$state/merge-report.txt status=0
	cp "$fork_dir/merge.sh" "$merge_script"
	: >"$report"
	local issue_args=() start
	((!rebuild)) || issue_args+=(--rebuild)
	start=$(git rev-parse HEAD)
	if ((dry_run)); then
		issue_args+=(--prefer-local)
	else
		issue_args+=(--open-issue "$origin_repo")
	fi
	bash "$merge_script" --base "$base" --remote origin --report "$report" "${issue_args[@]}" || status=$?
	say "merge outcome:"
	grep -v '^  ' "$report" | sed 's/^/  /'
	# A dry run may have merged local branches that are not on origin: they must not reach the next real run's push.
	# rerere keeps what the merges recorded.
	if ((dry_run)); then
		local merged_tree
		merged_tree=$(git rev-parse --short=12 'HEAD^{tree}')
		git reset -q --hard "$start"
		say "dry run: merged tree $merged_tree, firas/main put back at $(git rev-parse --short HEAD); no build, install, push or issue"
		((!status)) || die "merge failed (exit $status)" "$status"
		return 0
	fi
	if ((status)); then
		((rebuild)) || say "a conflict with an older merge of the same branches (or a rewritten branch): try fork/sync.sh --rebuild"
		die "merge failed (exit $status): the installed app is unchanged" "$status"
	fi

	local tree last_built=''
	tree=$(git rev-parse 'HEAD^{tree}')
	[[ ! -f $state/last-built ]] || last_built=$(cat "$state/last-built")
	if [[ $tree == "$last_built" ]] && ((!force)); then
		say "nothing changed since the last build (tree ${tree:0:12}): done"
		push_main
		return 0
	fi

	local version number tag
	version=$(upstream_version "$base")
	number=$(next_build_number "$version")
	tag=v$version-firas.$number
	say "build $tag from $(git rev-parse --short HEAD)"

	check_tools
	ensure_vscode
	link_upstream
	local slot=port/tools/build-slot
	if ((!skip_tests)); then
		say "cargo gc test -p app"
		(cd native && "../$slot" cargo gc test -p app)
	fi
	say "build-exthost"
	port/tools/fetch-builtin-extensions
	bun port/tools/build-exthost
	say "cargo gc build --release -p app"
	(cd native && "../$slot" cargo gc build --release -p app)
	# package-app reads the binary from native/target: copy it from a caller's shared target.
	if [[ -n ${CARGO_TARGET_DIR:-} && $(cd "$CARGO_TARGET_DIR" && pwd -P) != "$(cd native && pwd -P)/target" ]]; then
		mkdir -p native/target/release
		cp "$CARGO_TARGET_DIR/release/rscode" native/target/release/rscode
	fi

	local out_dir=$state/out
	local app="$out_dir/RSCode Firas.app"
	rm -rf "$out_dir"
	mkdir -p "$out_dir"
	say "package-app"
	# package-app exits non-zero when Gatekeeper rejects the ad-hoc signature (spctl): its codesign line decides.
	PRODUCT=$(cat fork/product.json) TAG=$tag IDENTITY=- OUT=$app REF=$vscode VSCODE_SRC=$vscode \
		VSCODE_GPUI_EXTENSIONS=$vscode/extensions bun port/tools/package-app | tee "$state/package.log" || true
	grep -q 'codesign --verify ok' "$state/package.log" || die "package-app failed: the installed app is unchanged"
	verify_app "$app"

	if ((install)); then
		install_app "$app"
	else
		say "--no-install: the app stays at $app"
	fi
	echo "$tree" >"$state/last-built"
	echo "$number" >"$state/build-number-$version"
	push_main
	if ((release)); then
		local zip
		zip=$(ls "$out_dir"/RSCode-*-darwin-*.zip)
		say "release $tag on $origin_repo"
		gh release create "$tag" "$zip" --repo "$origin_repo" --target "$(git rev-parse HEAD)" --title "RSCode Firas $tag" \
			--notes "RSCode Firas built from firas/main $(git rev-parse --short HEAD) on upstream $base." --latest=false
	fi
	say "done: $tag"
}

say() { echo "[$(date '+%Y-%m-%d %H:%M:%S')] $*"; }

die() {
	say "error: $1"
	exit "${2:-1}"
}

# One run at a time: a directory holding the owner's pid; a lock whose owner died is taken over.
take_lock() {
	local lock=$1 owner
	until mkdir "$lock" 2>/dev/null; do
		owner=$(cat "$lock/pid" 2>/dev/null || true)
		if [[ -n $owner ]] && ! kill -0 "$owner" 2>/dev/null; then
			rm -rf "$lock"
			continue
		fi
		die "another sync runs (pid ${owner:-unknown}, lock $lock)"
	done
	echo $$ >"$lock/pid"
	trap 'rm -rf "'"$lock"'"' EXIT
}

ensure_remote() {
	local name=$1 url=$2 current
	if current=$(git_repo remote get-url "$name" 2>/dev/null); then
		[[ ${current%.git} == "${url%.git}" ]] || say "warning: remote $name is $current, expected $url"
	else
		say "add remote $name $url"
		git_repo remote add "$name" "$url"
	fi
}

# The firas-main worktree on firas/main: local branch, else origin's, else a new one at the base.
ensure_worktree() {
	local base=$1
	if [[ -e $wt/.git ]]; then
		local branch
		branch=$(git -C "$wt" symbolic-ref --short HEAD 2>/dev/null || echo detached)
		[[ $branch == firas/main ]] || die "$wt is on $branch, not firas/main"
		return
	fi
	git_repo worktree prune
	if git_repo rev-parse -q --verify refs/heads/firas/main >/dev/null; then
		say "worktree $wt on the existing firas/main"
		git_repo worktree add --quiet "$wt" firas/main
	elif git_repo rev-parse -q --verify refs/remotes/origin/firas/main >/dev/null; then
		say "worktree $wt on firas/main from origin"
		git_repo worktree add --quiet -b firas/main "$wt" origin/firas/main
	else
		say "worktree $wt on a new firas/main at $base"
		git_repo worktree add --quiet --no-track -b firas/main "$wt" "$base^{commit}"
	fi
}

# The upstream version a build follows: the base tag's, or for a branch the newest release tag it contains.
upstream_version() {
	local tag
	tag=$(git describe --tags --abbrev=0 --match 'v[0-9]*' --exclude '*-*' "$1^{commit}")
	echo "${tag#v}"
}

next_build_number() {
	local version=$1 local_number=0 tag_number
	[[ ! -f $state/build-number-$version ]] || local_number=$(cat "$state/build-number-$version")
	tag_number=$(git tag -l "v$version-firas.*" | sed 's/.*-firas\.//' | grep -E '^[0-9]+$' | sort -n | tail -1)
	local n=$((local_number > ${tag_number:-0} ? local_number : ${tag_number:-0}))
	echo $((n + 1))
}

# VS Code 1.150.0 installed and compiled as .github/actions/setup does, with the Electron app package-app reads
# Info.plist from, linked as the worktree's upstream/. Seeded by an APFS clone of another checkout's upstream/ when
# there is one, so that checkout is never written to.
ensure_vscode() {
	if [[ ! -f $vscode/.rscode-firas-ready ]]; then
		if [[ ! -f $vscode/package.json ]]; then
			local seed=''
			for candidate in "$HOME"/Desktop/rscode-wt/*/upstream "$HOME/Desktop/rscode/upstream"; do
				if [[ -f $candidate/package.json && $(jq -r .version "$candidate/package.json") == 1.150.0 && ! -L $candidate ]]; then
					seed=$candidate
					break
				fi
			done
			rm -rf "$vscode"
			if [[ -n $seed ]]; then
				say "VS Code 1.150.0: clone of $seed"
				cp -cR "$seed" "$vscode"
			else
				say "VS Code 1.150.0: git clone"
				git clone --quiet --branch 1.150.0 --depth 1 https://github.com/microsoft/vscode "$vscode"
			fi
		fi
		say "VS Code 1.150.0: pnpm install and compile"
		(
			cd "$vscode"
			pnpm_install
			npx -y pnpm@12.16.0 run compile
		)
		touch "$vscode/.rscode-firas-ready"
	fi
	if [[ ! -f "$vscode/.build/electron/Code - OSS.app/Contents/Info.plist" ]]; then
		say "VS Code 1.150.0: Electron app (package-app reads its document types)"
		(cd "$vscode" && node build/lib/electron.ts)
	fi
}

# The prepared VS Code as the current worktree's upstream/, unless it has its own.
link_upstream() {
	if [[ ! -e upstream || -L upstream ]]; then
		ln -sfn "$vscode" upstream
	else
		say "using the worktree's own upstream/"
	fi
}

# pnpm install in the VS Code tree. GITHUB_TOKEN (else gh's token) lets ripgrep's postinstall download its binary
# without GitHub's anonymous rate limit (403). fsevents@1.2.13 is an optional dependency whose node-gyp build fails on
# current macOS and Node: its lines are labelled, and a failure that names only it does not stop the run.
pnpm_install() {
	local token=${GITHUB_TOKEN:-}
	[[ -n $token ]] || token=$(gh auth token 2>/dev/null || true)
	local out status=0
	out=$(mktemp)
	GITHUB_TOKEN=$token VSCODE_SKIP_NODE_VERSION_CHECK=1 npx -y pnpm@12.16.0 install >"$out" 2>&1 || status=$?
	sed -E '/fsevents|node-gyp|gyp (ERR|info|WARN)/s/^/[optional fsevents@1.2.13, ignored] /' "$out"
	if ((status)); then
		# Errors left once the fsevents and gyp lines are set aside: a real failure.
		if grep -E 'ERR|ELIFECYCLE|error' "$out" | grep -vqE 'fsevents|node-gyp|gyp '; then
			rm -f "$out"
			die "pnpm install failed (exit $status)"
		fi
		grep -q fsevents "$out" || { rm -f "$out"; die "pnpm install failed (exit $status)"; }
		say "pnpm install: only the optional fsevents@1.2.13 build failed (exit $status), ignored"
	fi
	rm -f "$out"
}

check_tools() {
	local tool
	for tool in cargo bun node jq zig git; do
		command -v "$tool" >/dev/null || die "$tool is not on PATH ($PATH)"
	done
	cargo gc --version >/dev/null 2>&1 || die "cargo-gc is missing: cargo install cargo-gc --version 0.2.0 --locked"
	[[ $(node --version) == v24.* ]] || say "warning: node $(node --version), the repo uses 24"
	[[ $(bun --version) == 1.4.5 ]] || say "warning: bun $(bun --version), the repo uses 1.4.5 (the app ships the host's bun)"
}

verify_app() {
	local app=$1 id
	codesign --verify --deep --strict "$app" || die "codesign --verify failed on $app"
	id=$(defaults read "$app/Contents/Info" CFBundleIdentifier)
	[[ $id == "$(jq -r .darwinBundleIdentifier fork/product.json)" ]] || die "bundle identifier is $id"
	say "codesign ok, bundle id $id"
	# app-smoke checks the language servers with timeout(1), which macOS has only with coreutils.
	if command -v timeout >/dev/null; then
		say "app-smoke"
		# Its encoding test runs `env PATH=/usr/bin:/bin timeout ...`, where Homebrew's timeout is not found: a copy
		# names it by its full path. The copy runs from the worktree, as app-smoke reads port/ from the current folder.
		local smoke=$state/app-smoke
		sed "s|PATH=/usr/bin:/bin timeout |PATH=/usr/bin:/bin $(command -v timeout) |" port/tools/app-smoke >"$smoke"
		APP=$app VSCODE_SRC=$vscode bash "$smoke" || die "app-smoke failed: the installed app is unchanged"
	else
		say "warning: app-smoke skipped, it needs timeout(1) (brew install coreutils)"
	fi
}

# Quits a running RSCode Firas, swaps the bundle in ~/Applications and opens it again if it was running.
install_app() {
	local app=$1 dest="$HOME/Applications/RSCode Firas.app" was_running=0
	mkdir -p "$HOME/Applications"
	local id
	id=$(jq -r .darwinBundleIdentifier fork/product.json)
	if pgrep -f "$dest/Contents/MacOS/rscode" >/dev/null; then
		was_running=1
		say "quit the running RSCode Firas"
		osascript -e "tell application id \"$id\" to quit" || true
		for _ in $(seq 120); do
			pgrep -f "$dest/Contents/MacOS/rscode" >/dev/null || break
			sleep 1
		done
		! pgrep -f "$dest/Contents/MacOS/rscode" >/dev/null || die "RSCode Firas did not quit in 2 minutes: not installed, the new app is at $app"
	fi
	rm -rf "$dest.new" "$dest.old"
	ditto "$app" "$dest.new"
	xattr -dr com.apple.quarantine "$dest.new" 2>/dev/null || true
	[[ ! -e $dest ]] || mv "$dest" "$dest.old"
	mv "$dest.new" "$dest"
	rm -rf "$dest.old"
	say "installed $dest"
	((!was_running)) || open "$dest"
}

# A rebuilt firas/main does not descend from origin's: it replaces it, unless origin moved since the fetch.
push_main() {
	if ((!push)); then
		say "--no-push: origin's firas/main is unchanged"
		return
	fi
	local args=(--quiet)
	((!rebuild)) || args+=(--force-with-lease=firas/main)
	if git push "${args[@]}" origin firas/main; then
		say "pushed firas/main to origin"
	else
		say "warning: the push of firas/main to origin failed"
	fi
}

main "$@"
exit
