#!/usr/bin/env bash
# Updates a featherplay built from this checkout: brings in the latest code, builds the
# release app and puts it in place of the installed one, then starts it. For a Mac that runs
# featherplay from source, until the project publishes macOS releases that update themselves.
#
#   packaging/macos/update.sh [--no-pull]
#
# 1. Refuses to start with uncommitted changes to tracked files, so nothing is lost.
# 2. Pulls this branch from its remote (fast-forward only), then merges the main project's
#    `main` (the remote named by UPSTREAM, default `upstream`) when it has new commits. A
#    merge that conflicts is undone, and the script stops with the app untouched.
#    --no-pull skips this step and builds what's checked out.
# 3. Builds the release binary and the bundle (packaging/macos/build-app.sh).
# 4. Quits the running featherplay as its Quit does (the session is saved), puts the new
#    bundle in place of APP (default /Applications/featherplay.app), and opens it. The old
#    bundle is kept until the new one is in place, and put back if that fails.
#
# Nothing is pushed: the merge stays on this checkout until you push it.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"

die() {
    echo "update: $*" >&2
    exit 1
}

[ "$(uname -s)" = Darwin ] || die "this updates the macOS app: run it on a Mac"

pull=1
for arg in "$@"; do
    case "$arg" in
        --no-pull) pull=0 ;;
        *) die "unknown argument: $arg" ;;
    esac
done

app=${APP:-/Applications/featherplay.app}
upstream=${UPSTREAM:-upstream}

if [ "$pull" = 1 ]; then
    git diff --quiet && git diff --cached --quiet ||
        die "uncommitted changes to tracked files: commit or stash them first"
    branch=$(git symbolic-ref --short HEAD) || die "not on a branch"
    echo "update: fetching"
    git fetch --quiet --all --prune
    if git rev-parse --verify --quiet "@{upstream}" >/dev/null; then
        git merge --quiet --ff-only "@{upstream}" ||
            die "$branch has commits its remote doesn't, and the remote has others: merge them first"
    fi
    if git rev-parse --verify --quiet "$upstream/main" >/dev/null; then
        new=$(git rev-list --count "HEAD..$upstream/main")
        if [ "$new" -gt 0 ]; then
            echo "update: merging $new new commit(s) from $upstream/main"
            if ! git merge --quiet --no-edit "$upstream/main"; then
                git merge --abort
                die "merging $upstream/main conflicts: nothing changed; merge it by hand"
            fi
        else
            echo "update: $upstream/main has nothing new"
        fi
    else
        echo "update: no remote '$upstream' (the main project): building this branch as it is"
    fi
fi

echo "update: building"
cargo build --release --locked -p featherplay
packaging/macos/build-app.sh --skip-build
built="$root/target/macos/featherplay.app"
[ -d "$built" ] || die "no bundle at $built"

if pgrep -f "$app/Contents/MacOS/featherplay" >/dev/null; then
    echo "update: quitting featherplay"
    osascript -e 'tell application "featherplay" to quit' >/dev/null 2>&1 || true
    for _ in $(seq 1 50); do
        pgrep -f "$app/Contents/MacOS/featherplay" >/dev/null || break
        sleep 0.2
    done
    pgrep -f "$app/Contents/MacOS/featherplay" >/dev/null &&
        die "featherplay didn't quit: quit it, then run this again with --no-pull"
fi

old=""
if [ -d "$app" ]; then
    old="$app.old-$$"
    mv "$app" "$old"
fi
if ! mv "$built" "$app"; then
    [ -n "$old" ] && mv "$old" "$app"
    die "couldn't put the new app at $app: the old one is back"
fi
[ -n "$old" ] && rm -rf "$old"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$app" || true

echo "update: featherplay $(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1) ($(git rev-parse --short HEAD)) at $app"
open -a "$app"
