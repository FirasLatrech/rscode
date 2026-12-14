# RSCode Firas

A personal build of RSCode that follows upstream (`rokartur/rscode`) with a few of the fork's branches merged in. It installs as `~/Applications/RSCode Firas.app`, beside a stock RSCode: its own bundle id (`com.firaslatrach.rscode`), URL protocol (`rscode-firas`) and data folder (`~/.rscode-firas`, once `fix/data-folder-name` reads `dataFolderName`). The in-app updater is off (`updateUrl` is empty); `fork/sync.sh` updates the app.

The branch `firas/main` is upstream's latest release tag (or `upstream/main`) merged with `fork/setup` (this folder) and every branch in `fork/branches`. It moves by merges only (no rebase), except with `fork/sync.sh --rebuild`, which starts it again from the base and replaces origin's copy. Everything the fork adds lives in new files under `fork/` (and `.github/workflows/fork-sync.yml`), so upstream merges never conflict there; `port/product.json` stays upstream's, and `fork/product.json` is merged over it when packaging.

## Files

- `sync.sh`: fetch, merge, build, check, install and push. `fork/sync.sh --help` lists the options.
- `merge.sh`: the merge steps, shared by `sync.sh` and the GitHub workflow.
- `branches`: the branches to merge, one per line, `#` for comments.
- `product.json`: what the build changes in product.json (names, bundle id, URL protocol, data folder, no updater).
- `com.firaslatrach.rscode-build.plist` and `install-launchd.sh`: the nightly job.

## Run it once

```sh
fork/sync.sh                 # latest upstream release tag
fork/sync.sh --base main     # upstream/main instead
fork/sync.sh --dry-run       # fetch and merge only, local branches first, then firas/main is put back: no build, install, push or issue
```

Other options: `--rebuild` (see "On a conflict"), `--no-push` (leave origin's `firas/main` alone), `--prepare-only` (prepare VS Code 1.150.0, the built-in extensions and the extension host, then stop), `--skip-tests`, `--no-install`, `--release` (a GitHub release on the fork with the zip), `--force` (build even when the tree was already built). The merges happen in the worktree `~/Desktop/rscode-wt/firas-main`, which the first run creates. A run builds only when the merged tree changed since the last good build (`~/.rscode-firas-build/last-built`). The first build also prepares VS Code 1.150.0 in `~/.rscode-firas-build/vscode-1.150.0` (an APFS copy of another checkout's `upstream/` when there is one, then `pnpm install`, `compile` and the Electron app `package-app` reads), which takes a while.

The app is signed ad hoc. If it is running, the script asks it to quit (save your work first: it waits two minutes, then gives up and leaves the old app), swaps the bundle and opens it again. `firas/main` is pushed to origin only after a good build.

## Nightly job

After the first run, install the job from the firas-main worktree, so it runs the `sync.sh` that `firas/main` carries:

```sh
~/Desktop/rscode-wt/firas-main/fork/install-launchd.sh
launchctl kickstart gui/$(id -u)/com.firaslatrach.rscode-build   # run it now
```

It runs `fork/sync.sh` every day at 03:30 (or when the Mac wakes after that). Remove it with `launchctl bootout gui/$(id -u)/com.firaslatrach.rscode-build` and delete `~/Library/LaunchAgents/com.firaslatrach.rscode-build.plist`.

`.github/workflows/fork-sync.yml` does the merge on GitHub every day too, runs the Linux tests and pushes `firas/main`. It runs only in `FirasLatrech/rscode`, and a scheduled workflow runs from the default branch, so make `firas/main` the fork's default branch.

## Add or remove a branch

Edit `fork/branches` on the `fork/setup` branch, commit and push it to origin. The next sync merges `fork/setup` first and then reads the list from the merged tree. A branch is taken from origin, else from the local branch (one not pushed yet works on the Mac only). When a branch has landed upstream, the log says `in upstream: <branch> ... remove it from fork/branches`; it is skipped until you remove it.

Removing a branch from the list does not take its commits out of `firas/main` (merges are never undone). To drop a merged branch, revert its merge commit on `firas/main` (`git revert -m 1 <merge>`).

## On a conflict

The merge is aborted, the other branches are still tried, and the run stops before building: the installed app stays as it is. An issue labelled `sync-conflict` on `FirasLatrech/rscode` names the branch, the files and the base SHA (a second run comments on the open issue instead of opening another). To fix it:

```sh
cd ~/Desktop/rscode-wt/firas-main
git merge <branch>     # resolve the files, then
git commit --no-edit
fork/sync.sh
```

git rerere (`merge.sh` turns it on in the repository's config) records the resolution, and a later merge that rerere resolves completely is committed and the run goes on. Or fix the branch itself (merge upstream into it) and push it.

When the fork has issues turned off, the conflict is only written to the log. If a branch was rewritten, or a branch that grew conflicts with an older merge of it in `firas/main`, run `fork/sync.sh --rebuild`: `firas/main` goes back to the base and every branch is merged again, rerere replaying the resolutions it recorded. rerere replays conflicted hunks only, so a resolution that also changed a file without a conflict has to be redone by hand.

## Logs

`~/Library/Logs/rscode-firas/sync-<date>.log`, one per day (a terminal run also prints it). The nightly job's own launchd output goes to `~/Library/Logs/rscode-firas/launchd.log`. State: `~/.rscode-firas-build` (last built tree, build numbers, the packaged app in `out/`, `merge-report.txt`).
