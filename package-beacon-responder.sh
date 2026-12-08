#!/bin/bash
# Packages the Beacon responder for all three boards into one zip on the Desktop:
#   Debian BeagleBone (ARM, systemd), Yocto x86_64 (SysV), Yocto ARM (SysV).
# Run from the Beacon project folder (the one with Cargo.toml and beacon-responder/):
#     bash package-beacon-responder.sh
# The two installer scripts must be in this folder (or in ./device).
set -e
STAMP=$(date +%Y%m%d)
NAME="meveic-beacon-responder-installer-$STAMP"
DESK=$(xdg-user-dir DESKTOP 2>/dev/null || true)
[ -d "$DESK" ] || DESK="$HOME/Desktop"
mkdir -p "$DESK"

[ -f Cargo.toml ] && [ -d beacon-responder ] || {
    echo "✗ Run this from the Beacon project folder (needs Cargo.toml and beacon-responder/)"; exit 1; }
command -v zip >/dev/null || { echo "✗ zip is not installed. Run: sudo apt install zip"; exit 1; }

find_file() { for p in "./$1" "./device/$1"; do [ -f "$p" ] && { echo "$p"; return 0; }; done; return 1; }
SYSV=$(find_file install-responder-sysv.sh)    || { echo "✗ install-responder-sysv.sh not found in this folder"; exit 1; }
SYSD=$(find_file install-responder-systemd.sh) || { echo "✗ install-responder-systemd.sh not found in this folder"; exit 1; }

# build_one <target with glibc suffix> <prebuilt name> <arch pattern for `file`> <label>
build_one() {
    local target=$1 prebuilt=$2 pat=$3 label=$4
    local triple=${target%%.[0-9]*}                      # cargo's folder name has no glibc suffix
    local out="target/$triple/release/beacon-responder"
    echo "── Building $label ($target) ──" >&2
    rustup target add "$triple" >/dev/null 2>&1 || true
    if ! cargo zigbuild --release -p beacon-responder --target "$target" >&2; then
        if [ -f "$prebuilt" ]; then
            echo "⚠ build failed, using the existing $prebuilt" >&2
            out="$prebuilt"
        else
            echo "✗ build failed for $label and there is no $prebuilt to fall back on" >&2; exit 1
        fi
    fi
    [ -f "$out" ] || { echo "✗ $out was not produced" >&2; exit 1; }
    if [ "$SKIP_ARCH_CHECK" != 1 ]; then
        file "$out" | grep -q "$pat" || { echo "✗ $out is not a $label program" >&2; exit 1; }
    fi
    echo "$out"
}
ARM=$(build_one armv7-unknown-linux-gnueabihf.2.28 beacon-responder-armv7 'ARM' "ARM 32-bit")
X86=$(build_one x86_64-unknown-linux-gnu.2.17 beacon-responder-x86_64 'x86-64' "x86_64")

echo "── Collecting files ──"
STAGE=$(mktemp -d); D="$STAGE/$NAME"
mkdir -p "$D/1-debian-beaglebone-arm" "$D/2-yocto-x86_64" "$D/3-yocto-arm"

cp "$ARM" "$D/1-debian-beaglebone-arm/beacon-responder"
cp "$SYSD" "$D/1-debian-beaglebone-arm/install-responder-systemd.sh"
cp "$X86" "$D/2-yocto-x86_64/beacon-responder"
cp "$SYSV" "$D/2-yocto-x86_64/install-responder-sysv.sh"
cp "$ARM" "$D/3-yocto-arm/beacon-responder"
cp "$SYSV" "$D/3-yocto-arm/install-responder-sysv.sh"
chmod 755 "$D"/*/beacon-responder "$D"/*/install-responder-*.sh

cat > "$D/README.txt" <<TXT
MEVEIC Beacon responder: installer package ($STAMP)

Beacon is the desktop app that finds MEVEIC devices on the network. A small program on each
device, the responder, answers Beacon's signed requests. Install it on every device you want
Beacon to find. Nothing else on the device changes.

WHICH FOLDER FOR WHICH BOARD
  1-debian-beaglebone-arm   Debian on the BeagleBone (ARM 32-bit, systemd)
  2-yocto-x86_64            Yocto on an x86 64-bit board (SysV init)
  3-yocto-arm               Yocto on an ARM 32-bit board (SysV init)

Each folder has the program, the installer for that board, and its own INSTALL.txt with the
exact commands. Use only the folder that matches the board.

HOW TO TELL WHICH BOARD IS WHICH
  Run "uname -m" on it. x86_64 means folder 2. armv7l means folder 1 (Debian, it has systemctl)
  or folder 3 (Yocto, no systemctl).

WHAT THE RESPONDER DOES
  - Listens on UDP 47117 and answers only requests signed with the fleet secret. A request with
    a wrong signature gets no reply at all.
  - A reply is never bigger than the request. It limits itself to 10 replies a second overall
    and 2 a second per sender.
  - It reports model, serial, hostname, version, the device IPs and the web port (80). The
    recovery address 10.91.10.245 is never reported.
  - Cost: about 2.3 MB of memory and almost no CPU when idle.
  - It starts at boot (also after a power cut) and restarts itself 5 seconds after a crash.

THE FLEET SECRET AND THE KEY FILE
  Each device needs /etc/dp-monitor/discovery.key (root only, mode 600):
      SECRET=<fleet secret>
      SERIAL=<device serial>
      MODEL=<model>
  The installer creates it (asks for the secret and serial, or reads DP_DISCOVERY_SECRET,
  DP_SERIAL and DP_MODEL from the environment). The secret must match the one typed into Beacon.
  The test secret "dev-secret" must be replaced with a long random secret on every device and
  in Beacon at the same time. Never put the real secret into an image or into git.

FIREWALL
  Allow inbound UDP 47117 on eth0. If the device firewall blocks unknown inbound traffic, add
  this rule and keep it in the saved rules. Without it Beacon cannot see the device.

IF YOU BUILD IT INTO THE OS IMAGE INSTEAD OF RUNNING THE INSTALLER
  1. Put the program at /usr/local/bin/beacon-responder (mode 755).
  2. Yocto: copy the init script out of the installer (between << 'BRINIT' and BRINIT) to
     /etc/init.d/beacon-responder (mode 755) and link it:
        /etc/rc5.d/S11beacon-responder  /etc/rc0.d/K24beacon-responder  /etc/rc6.d/K24beacon-responder
     Debian: copy the unit out of the installer (between << 'BRUNIT' and BRUNIT) to
     /etc/systemd/system/beacon-responder.service and run: systemctl enable beacon-responder
  3. Write the key file for each device at provisioning.
TXT

cat > "$D/1-debian-beaglebone-arm/INSTALL.txt" <<'TXT'
Debian BeagleBone (ARM 32-bit, systemd)

1. From your PC, copy this folder's two files to the board (use the board's IP):
     scp beacon-responder install-responder-systemd.sh debian@<board IP>:/home/debian/
2. On the board:
     cd /home/debian
     sudo sh install-responder-systemd.sh /home/debian/beacon-responder
   It asks for the fleet secret (nothing shows as you type) and the serial (Enter = hostname).
   You should see "beacon-responder is running and starts at every boot".
3. Check:      systemctl is-active beacon-responder        (must say active)
4. Reboot test: sudo reboot, then run step 3 again and scan in Beacon.
5. Crash test:  sudo systemctl kill -s KILL beacon-responder ; sleep 7 ; systemctl is-active beacon-responder
To remove:  sudo systemctl disable --now beacon-responder; sudo rm /etc/systemd/system/beacon-responder.service /usr/local/bin/beacon-responder
TXT

for d in 2-yocto-x86_64 3-yocto-arm; do
cat > "$D/$d/INSTALL.txt" <<'TXT'
Yocto (SysV init, BusyBox)

1. From your PC, copy this folder's two files to the board (use the board's IP).
   The -O is needed because Yocto's SSH server has no SFTP, and the colon at the end matters:
     scp -O beacon-responder install-responder-sysv.sh root@<board IP>:
2. On the board (the files are in the root home folder):
     chmod +x beacon-responder
     sh install-responder-sysv.sh $(pwd)/beacon-responder
   It asks for the fleet secret (nothing shows as you type) and the serial (Enter = hostname).
   You should see "boot service installed", "running" and "listening on UDP 47117".
3. Check:      /etc/init.d/beacon-responder status         (must say running)
4. Reboot test: reboot, then run step 3 again and scan in Beacon.
5. Crash test:  kill $(cat /var/run/beacon-responder.pid) ; sleep 7 ; /etc/init.d/beacon-responder status
To remove:  /etc/init.d/beacon-responder stop; rm /etc/init.d/beacon-responder /etc/rc5.d/S11beacon-responder /etc/rc0.d/K24beacon-responder /etc/rc6.d/K24beacon-responder /usr/local/bin/beacon-responder
TXT
done

echo "── Zipping ──"
( cd "$STAGE" && zip -qr "$DESK/$NAME.zip" "$NAME" )
rm -rf "$STAGE"
echo "✓ $DESK/$NAME.zip"
unzip -l "$DESK/$NAME.zip" | awk '{print $4}' | grep -v '/$' | grep -v '^source/' | sed -n '1,40p' | grep -E 'README|INSTALL|beacon-responder$|install-responder' 
