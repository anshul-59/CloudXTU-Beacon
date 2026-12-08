#!/bin/sh
# Install the Beacon responder as a boot service on a SysV/BusyBox board (Yocto x86).
# Run as root:   sh install-responder-sysv.sh /path/to/beacon-responder
# Safe to run again. It does not touch the setup script or any other service.
#
# First time it asks for the fleet secret and the device serial (or reads
# DP_DISCOVERY_SECRET / DP_SERIAL / DP_MODEL from the environment). The secret is
# only written to /etc/dp-monitor/discovery.key (mode 600), never to this script.
set -e
SRC="$1"
[ "$(id -u)" -eq 0 ] || { echo "Run as root"; exit 1; }
[ -f "$SRC" ] || { echo "Usage: sh $0 /path/to/beacon-responder"; exit 1; }

BIN=/usr/local/bin/beacon-responder
KEY=/etc/dp-monitor/discovery.key
INIT=/etc/init.d/beacon-responder

# 1. Program (stop a running copy first so the file is not busy)
[ -x "$INIT" ] && "$INIT" stop >/dev/null 2>&1 || true
mkdir -p /usr/local/bin
cp "$SRC" "$BIN" && chmod 755 "$BIN"
echo "✓ installed $BIN"

# 2. Key file (only when missing; an existing one is kept)
if [ -s "$KEY" ]; then
    chmod 600 "$KEY"
    echo "✓ $KEY already present, left unchanged"
else
    SECRET="$DP_DISCOVERY_SECRET"
    if [ -z "$SECRET" ]; then
        printf 'Fleet secret (not shown): '
        stty -echo 2>/dev/null || true
        read -r SECRET
        stty echo 2>/dev/null || true
        echo ""
    fi
    [ -n "$SECRET" ] || { echo "✗ no secret given"; exit 1; }
    SERIAL="$DP_SERIAL"
    if [ -z "$SERIAL" ]; then
        DEF="$(hostname)"
        printf 'Device serial [%s]: ' "$DEF"
        read -r SERIAL
        SERIAL="${SERIAL:-$DEF}"
    fi
    mkdir -p /etc/dp-monitor
    umask 077
    printf '# Beacon discovery. Root only.\nSECRET=%s\nSERIAL=%s\nMODEL=%s\n' \
        "$SECRET" "$SERIAL" "${DP_MODEL:-}" > "$KEY.tmp"
    chmod 600 "$KEY.tmp"
    mv "$KEY.tmp" "$KEY"
    echo "✓ wrote $KEY (mode 600)"
fi

# 3. Init script: starts at boot, restarts the program 5 s after any crash
cat > "$INIT" << 'BRINIT'
#!/bin/sh
# /etc/init.d/beacon-responder - answers signed Beacon discovery probes (SysV)
NAME=beacon-responder
BIN=/usr/local/bin/beacon-responder
KEY=/etc/dp-monitor/discovery.key
LOOPPID=/var/run/$NAME.loop.pid
CHILDPID=/var/run/$NAME.pid

alive() { [ -f "$1" ] && kill -0 "$(cat "$1")" 2>/dev/null; }

supervise() {
    while :; do
        "$BIN" --key "$KEY" >/dev/null 2>&1 &
        echo $! > "$CHILDPID"
        wait $!
        sleep 5
    done
}

do_start() {
    alive "$LOOPPID" && { echo "$NAME: already running"; return 0; }
    [ -x "$BIN" ] || { echo "$NAME: $BIN missing"; return 1; }
    [ -s "$KEY" ] || { echo "$NAME: $KEY missing, discovery stays off"; return 0; }
    echo "Starting $NAME"
    supervise >/dev/null 2>&1 </dev/null &
    echo $! > "$LOOPPID"
    sleep 1
    alive "$CHILDPID" || echo "$NAME: exited at once. Run  $BIN --key $KEY  to see why"
}

do_stop() {
    echo "Stopping $NAME"
    alive "$LOOPPID" && kill "$(cat "$LOOPPID")" 2>/dev/null
    alive "$CHILDPID" && kill "$(cat "$CHILDPID")" 2>/dev/null
    rm -f "$LOOPPID" "$CHILDPID"
}

case "$1" in
    start)   do_start ;;
    stop)    do_stop ;;
    restart) do_stop; do_start ;;
    status)  if alive "$CHILDPID"; then echo "$NAME running (pid $(cat "$CHILDPID"))"; else echo "$NAME stopped"; exit 3; fi ;;
    *) echo "Usage: $0 {start|stop|restart|status}"; exit 1 ;;
esac
exit 0
BRINIT
chmod 755 "$INIT"
mkdir -p /etc/rc5.d /etc/rc0.d /etc/rc6.d
ln -sf "$INIT" /etc/rc5.d/S11beacon-responder
for rl in rc0.d rc6.d; do ln -sf "$INIT" /etc/$rl/K24beacon-responder; done
echo "✓ boot service installed (starts after dp-monitor, stops at shutdown)"

# 4. Start now and check
"$INIT" restart
sleep 1
"$INIT" status || true
if netstat -uln 2>/dev/null | grep -q ':47117 '; then
    echo "✓ listening on UDP 47117"
else
    echo "⚠ not listening on UDP 47117 yet. Run: $BIN --key $KEY"
fi
