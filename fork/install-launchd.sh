#!/usr/bin/env bash
# Installs the nightly RSCode Firas build (03:30) as a LaunchAgent: fills fork/com.firaslatrach.rscode-build.plist
# with this checkout's fork/sync.sh and $HOME, copies it to ~/Library/LaunchAgents and (re)loads it.
# Run it from the firas-main worktree, so the nightly job runs the sync.sh that firas/main carries:
#   ~/Desktop/rscode-wt/firas-main/fork/install-launchd.sh
# Remove: launchctl bootout gui/$(id -u)/com.firaslatrach.rscode-build && rm ~/Library/LaunchAgents/com.firaslatrach.rscode-build.plist
set -euo pipefail
label=com.firaslatrach.rscode-build
fork_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
target=$HOME/Library/LaunchAgents/$label.plist
mkdir -p "$HOME/Library/LaunchAgents" "$HOME/Library/Logs/rscode-firas"
sed -e "s#__SYNC__#$fork_dir/sync.sh#g" -e "s#__HOME__#$HOME#g" "$fork_dir/$label.plist" >"$target"
plutil -lint "$target" >/dev/null
launchctl bootout "gui/$(id -u)/$label" 2>/dev/null || true
launchctl bootstrap "gui/$(id -u)" "$target"
echo "installed $target, running $fork_dir/sync.sh daily at 03:30"
echo "run it now: launchctl kickstart gui/$(id -u)/$label"
