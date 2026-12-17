#!/bin/bash
# One command to build Beacon for Windows and Linux on GitHub and download the result.
#
#   ./build-beacon.sh            build the current branch
#
# It pushes the current branch to Gitea (origin) and GitHub (github), starts the
# "Build Beacon" workflow on GitHub, waits for it, and puts two zips on the Desktop:
#   Beacon-windows-<date>.zip   Beacon.exe (double-click) + Beacon-setup.exe (installer)
#   Beacon-linux-<date>.zip     Beacon-x86_64.AppImage (double-click)
# The raw downloads stay in ~/Desktop/beacon-build-<date-time>/.
#
# Needs: gh (GitHub CLI) signed in once with "gh auth login".
set -euo pipefail
cd "$(dirname "$0")"

REPO=anshul-59/CloudXTU-Beacon
WORKFLOW=build-beacon.yml
BRANCH=$(git rev-parse --abbrev-ref HEAD)
OUT="$HOME/Desktop/beacon-build-$(date +%Y%m%d-%H%M)"

fail() { echo "✗ $*"; exit 1; }

command -v gh >/dev/null || fail "gh is not installed: sudo apt install -y gh && gh auth login"
command -v zip >/dev/null || fail "zip is not installed: sudo apt install -y zip"
gh auth status >/dev/null 2>&1 || fail "gh is not signed in: gh auth login"
[ -f ".github/workflows/$WORKFLOW" ] || fail "this branch ($BRANCH) has no .github/workflows/$WORKFLOW"
if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
    git status --short --untracked-files=no
    fail "you have changes that are not committed; commit them first (the build uses what is pushed)"
fi

echo "── Pushing $BRANCH ($(git log --oneline -1)) ──"
git push origin "$BRANCH" || echo "⚠ push to Gitea (origin) failed; continuing with GitHub"
git push github "$BRANCH"
COMMIT=$(git rev-parse HEAD)

echo "── Starting the build on GitHub ──"
gh workflow run "$WORKFLOW" --repo "$REPO" --ref "$BRANCH"

# Find the run for this exact commit (it takes a few seconds to appear).
RUN=""
for _ in $(seq 1 20); do
    sleep 3
    RUN=$(gh run list --repo "$REPO" --workflow "$WORKFLOW" --branch "$BRANCH" --limit 5 \
          --json databaseId,headSha,event -q "[.[] | select(.headSha==\"$COMMIT\" and .event==\"workflow_dispatch\")][0].databaseId")
    [ -n "$RUN" ] && break
done
[ -n "$RUN" ] || fail "the build did not start; look at https://github.com/$REPO/actions"
echo "   run $RUN: https://github.com/$REPO/actions/runs/$RUN"

echo "── Waiting for Windows and Linux (a few minutes) ──"
if ! gh run watch "$RUN" --repo "$REPO" --exit-status --interval 15; then
    echo ""
    echo "✗ The build failed. The error lines:"
    gh run view "$RUN" --repo "$REPO" --log-failed | tail -40
    exit 1
fi

echo "── Downloading ──"
mkdir -p "$OUT"
gh run download "$RUN" --repo "$REPO" -D "$OUT"
chmod +x "$OUT"/Beacon-linux/*.AppImage

echo "── Zipping ──"
STAMP=$(date +%Y%m%d-%H%M)
WZIP="$HOME/Desktop/Beacon-windows-$STAMP.zip"
LZIP="$HOME/Desktop/Beacon-linux-$STAMP.zip"
cat > "$OUT/Beacon-windows/HOW TO OPEN.txt" <<'TXT'
Beacon for Windows 10 / 11

Double-click Beacon.exe to open it. Nothing to install.

First time only:
 - "Windows protected your PC": click "More info", then "Run anyway".
 - Windows Firewall asks: click "Allow" (Beacon needs the network to find devices).

If Beacon.exe does not open on an older Windows 10 PC, run Beacon-setup.exe
instead: it installs Beacon (and Microsoft WebView2 if it is missing) and adds
it to the Start menu.
TXT
cat > "$OUT/Beacon-linux/HOW TO OPEN.txt" <<'TXT'
Beacon for Linux (Ubuntu / Debian desktop, 22.04 or newer, 64-bit)

Double-click Beacon-x86_64.AppImage to open it. Nothing to install.
The first time, Beacon adds itself to the app menu and the dock shows its icon.

If double-clicking does nothing:
 - right-click the file > Properties > allow "Executable as Program", or run
   chmod +x Beacon-x86_64.AppImage
 - if it says FUSE is missing, run once:  sudo apt install libfuse2
TXT
(cd "$OUT/Beacon-windows" && zip -q -9 "$WZIP" Beacon.exe Beacon-setup.exe "HOW TO OPEN.txt")
(cd "$OUT/Beacon-linux" && zip -q -9 "$LZIP" Beacon-x86_64.AppImage "HOW TO OPEN.txt")

echo ""
ls -lh "$WZIP" "$LZIP"
echo ""
echo "✓ Send these two files:"
echo "   Windows: $WZIP"
echo "   Linux:   $LZIP"
