#!/usr/bin/env bash
# Merges the fork's branches into the checked-out firas/main (run inside that worktree), used by fork/sync.sh on the
# Mac and by .github/workflows/fork-sync.yml. Order: origin's firas/main (when another machine or CI moved it), the
# base (an upstream release tag or upstream/main), the fork branch that holds fork/ (fork/setup), then each branch of
# fork/branches as the merged tree lists it. Merges only, never a rebase or a force push, with git rerere (turned on
# in the repository's config, so a resolution committed by hand is recorded too): a conflict resolved once is replayed
# next time, and a merge whose every file rerere resolved is committed and the run goes on.
#
# A branch whose commits are already in the base (an ancestor, or `git cherry` finds every patch there) is skipped
# with a note to remove it from fork/branches. On a conflict the merge is aborted, the branch is reported and the
# remaining branches are still tried, so one run names every conflict; the exit status is then 2.
#
# --rebuild starts firas/main again from the base (a hard reset, origin's firas/main left out) and merges every branch
# afresh, rerere replaying the recorded resolutions: for a firas/main that a feature branch's rewrite, or an older
# resolution of the same branches, keeps from merging. rerere replays only the conflicted hunks: a merge that also had
# to change a file without a conflict (a field another branch now needs) breaks the build until it is redone by hand.
#
# Usage: fork/merge.sh --base <ref> [--remote origin] [--fork-branch fork/setup] [--prefer-local] [--rebuild] [--report <file>] [--open-issue <owner/repo>]
#   --prefer-local  takes a branch from the local one when there is one, else the remote's (a dry run of local work)
#   --report      appends one "<outcome> <branch>" line per branch, and the conflict details, to <file>
#   --rebuild     resets firas/main to the base and merges everything again (see above)
#   --open-issue  opens (or comments on) an issue labelled sync-conflict per conflicting branch, with gh; when the
#                 repository has issues off, or gh fails, the conflict is only logged
set -euo pipefail

main() {
	local base='' remote=origin fork_branch=fork/setup report=/dev/null issue_repo='' rebuild=0
	prefer_local=0
	while (($#)); do
		case $1 in
			--base) base=$2; shift 2 ;;
			--remote) remote=$2; shift 2 ;;
			--fork-branch) fork_branch=$2; shift 2 ;;
			--prefer-local) prefer_local=1; shift ;;
			--rebuild) rebuild=1; shift ;;
			--report) report=$2; shift 2 ;;
			--open-issue) issue_repo=$2; shift 2 ;;
			*) echo "merge.sh: unknown argument $1" >&2; exit 64 ;;
		esac
	done
	[[ -n $base ]] || { echo "merge.sh: --base is required" >&2; exit 64; }

	local branch
	branch=$(git symbolic-ref --short HEAD)
	[[ $branch == firas/main ]] || { echo "merge.sh: on $branch, expected firas/main" >&2; exit 1; }
	if [[ -n $(git status --porcelain --untracked-files=no) ]] || git rev-parse -q --verify MERGE_HEAD >/dev/null; then
		echo "merge.sh: the worktree has uncommitted changes or an unfinished merge: commit or clean it first" >&2
		exit 1
	fi

	# In the repository's config: the merges below and a conflict resolved by hand later (fork/README.md) both use it.
	git config rerere.enabled true
	git config rerere.autoUpdate true

	local base_sha
	base_sha=$(git rev-parse --verify "$base^{commit}")
	conflicts=()

	if ((rebuild)); then
		echo "rebuild: firas/main reset from $(git rev-parse --short HEAD) to $base ($(git rev-parse --short "$base_sha"))"
		git reset -q --hard "$base_sha"
		echo "rebuilt-from $(git rev-parse --short "$base_sha")" >>"$report"
	fi
	if [[ -n $issue_repo ]] && [[ $(gh repo view "$issue_repo" --json hasIssuesEnabled --jq .hasIssuesEnabled 2>/dev/null) != true ]]; then
		echo "issues are off on $issue_repo (or gh cannot read it): conflicts are only logged"
		issue_repo=''
	fi

	local remote_main="refs/remotes/$remote/firas/main"
	if ((!rebuild)) && git rev-parse -q --verify "$remote_main" >/dev/null; then
		merge_one "$remote/firas/main" "$remote_main" origin
	fi
	merge_one "$base" "$base_sha" base
	merge_one "$fork_branch" "$(resolve "$fork_branch")" fork

	local line
	if [[ -f fork/branches ]]; then
		while IFS= read -r line || [[ -n $line ]]; do
			line=${line%%#*}
			line=$(echo "$line" | xargs)
			[[ -n $line ]] || continue
			merge_one "$line" "$(resolve "$line")" branch
		done < fork/branches
	else
		echo "warning: no fork/branches after merging $fork_branch"
	fi

	echo "firas/main is $(git rev-parse --short HEAD), tree $(git rev-parse --short 'HEAD^{tree}')"
	if ((${#conflicts[@]})); then
		echo "conflicts: ${conflicts[*]}"
		exit 2
	fi
}

# The branch on the remote, else the local one (a branch not pushed yet), else nothing; the other way round with
# --prefer-local.
resolve() {
	local ref refs=("refs/remotes/$remote/$1" "refs/heads/$1")
	((!prefer_local)) || refs=("refs/heads/$1" "refs/remotes/$remote/$1")
	for ref in "${refs[@]}"; do
		if git rev-parse -q --verify "$ref^{commit}" >/dev/null; then
			echo "$ref"
			return
		fi
	done
}

# merge_one <name> <ref> <kind>: kind is origin, base, fork or branch (only a listed branch can be "in upstream").
merge_one() {
	local name=$1 ref=$2 kind=$3
	if [[ -z $ref ]]; then
		echo "missing: $name (not on $remote, not local): left out of this build"
		echo "missing $name" >>"$report"
		return
	fi
	local sha
	sha=$(git rev-parse "$ref^{commit}")
	if [[ $kind == branch ]] && { git merge-base --is-ancestor "$sha" "$base_sha" || ! git cherry "$base_sha" "$sha" | grep -q '^+'; }; then
		echo "in upstream: $name ($(git rev-parse --short "$sha")) is already in $base: remove it from fork/branches"
		echo "in-upstream $name" >>"$report"
		return
	fi
	if git merge-base --is-ancestor "$sha" HEAD; then
		echo "up to date: $name"
		echo "up-to-date $name" >>"$report"
		return
	fi
	local out
	out=$(mktemp)
	if git merge --no-edit -m "Merge $name into firas/main" "$ref" >"$out" 2>&1; then
		echo "merged: $name ($(git rev-parse --short "$sha"))"
		echo "merged $name" >>"$report"
		rm -f "$out"
		return
	fi
	local unmerged
	unmerged=$(git diff --name-only --diff-filter=U)
	# rerere replayed a recorded resolution for every file (autoUpdate staged them): the merge only waits for its commit.
	if git rev-parse -q --verify MERGE_HEAD >/dev/null && [[ -z $unmerged ]]; then
		git commit --no-edit -q
		echo "merged: $name ($(git rev-parse --short "$sha")), conflicts resolved by rerere"
		echo "merged-rerere $name" >>"$report"
		rm -f "$out"
		return
	fi
	echo "conflict: $name ($(git rev-parse --short "$sha"))"
	sed 's/^/  /' "$out"
	rm -f "$out"
	local head
	head=$(git rev-parse HEAD)
	git merge --abort 2>/dev/null || git reset -q --merge
	conflicts+=("$name")
	{
		echo "conflict $name"
		echo "  branch $name at $sha"
		echo "  base $base at $base_sha"
		echo "  firas/main at $head"
		if [[ -n $unmerged ]]; then
			echo "$unmerged" | sed 's/^/  file /'
		else
			echo "  no unmerged paths (see the merge output in the log)"
		fi
	} >>"$report"
	if [[ -n $issue_repo ]]; then
		# A failing gh (network, rights) must not stop the remaining branches: the log keeps the conflict.
		open_issue "$name" "$sha" "$head" "$unmerged" || echo "  could not open an issue on $issue_repo: the conflict is only logged"
	fi
}

open_issue() {
	local name=$1 sha=$2 head=$3 files=$4
	local title="Sync conflict: $name on $base"
	local body
	body=$(printf 'Merging `%s` (%s) into `firas/main` (%s) conflicts.\n\nBase: `%s` at %s\n\nConflicting files:\n%s\n\nResolve it in the firas-main worktree: `git merge %s`, fix the files, commit (rerere records the resolution), then run `fork/sync.sh` again. If the branch landed upstream, remove it from `fork/branches`.\n' \
		"$name" "$sha" "$head" "$base" "$base_sha" "$(echo "${files:-(none listed)}" | sed 's/^/- `/; s/$/`/')" "$name")
	gh label create sync-conflict --repo "$issue_repo" --color B60205 --description 'firas/main could not merge a branch' --force >/dev/null || return
	local number url
	number=$(gh issue list --repo "$issue_repo" --label sync-conflict --state open --search "\"$title\" in:title" --json number,title --jq "map(select(.title == \"$title\")) | .[0].number // empty") || return
	if [[ -n $number ]]; then
		gh issue comment "$number" --repo "$issue_repo" --body "$body" >/dev/null || return
		echo "  commented on issue #$number"
	else
		url=$(gh issue create --repo "$issue_repo" --label sync-conflict --title "$title" --body "$body") || return
		echo "  opened $url"
	fi
}

main "$@"
exit
