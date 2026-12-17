#!/bin/sh
# Install the Beacon responder as a systemd service (Debian)..
# Run as root:   sudo sh install-responder-systemd.sh /path/to/beacon-responder
# Safe to run again. It does not touch the setup script or any other service.
#
# First time it asks for the fleet secret and the device serial (or reads
# DP_DISCOVERY_SECRET / DP_SERIAL / DP_MODEL from the environment). The secret is
# only written to /etc/dp-monitor/discovery.key (mode 600), never to this script.
set -e
SRC="$1"
[ "$(id -u)" -eq 0 ] || { echo "Run with sudo"; exit 1; }
[ -f "$SRC" ] || { echo "Usage: sudo sh $0 /path/to/beacon-responder"; exit 1; }

BIN=/usr/local/bin/beacon-responder
KEY=/etc/dp-monitor/discovery.key

# 1. Program (stop a running copy first so the file is not busy)
systemctl stop beacon-responder 2>/dev/null || true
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

# 3. systemd unit: starts at boot, restarts 5 s after any crash
cat > /etc/systemd/system/beacon-responder.service << 'BRUNIT'
[Unit]
Description=Beacon discovery responder (answers signed probes only)
After=network.target
ConditionPathExists=/etc/dp-monitor/discovery.key

[Service]
Type=simple
ExecStart=/usr/local/bin/beacon-responder --key /etc/dp-monitor/discovery.key
Restart=always
RestartSec=5
SyslogIdentifier=beacon-responder
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes

[Install]
WantedBy=multi-user.target
BRUNIT
systemctl daemon-reload
systemctl enable beacon-responder
systemctl restart beacon-responder
sleep 1
if systemctl is-active --quiet beacon-responder; then
    echo "✓ beacon-responder is running and starts at every boot"
else
    echo "⚠ not running. See: journalctl -u beacon-responder --no-pager | tail"
fi
