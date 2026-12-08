#!/bin/sh
# Step 5f. Beacon discovery key. Idempotent.
# Usage:  DP_DISCOVERY_SECRET=<fleet secret> DP_SERIAL=<serial> DP_MODEL=<model> sudo -E sh step-5f-discovery-key.sh
# The secret is never stored in this script. It comes from the environment.
set -e
KEY=/etc/dp-monitor/discovery.key

if [ -z "$DP_DISCOVERY_SECRET" ]; then
    if [ -f "$KEY" ]; then
        chmod 600 "$KEY"; chown root:root "$KEY" 2>/dev/null || true
        echo "✓ discovery key already present, left unchanged"
        exit 0
    fi
    echo "! DP_DISCOVERY_SECRET not set, discovery stays off on this device"
    exit 0
fi
[ -n "$DP_SERIAL" ] || { echo "✗ DP_SERIAL is required"; exit 1; }

mkdir -p /etc/dp-monitor
umask 077
TMP="$KEY.tmp"
printf '# Beacon discovery. Root only.\nSECRET=%s\nSERIAL=%s\nMODEL=%s\n' \
    "$DP_DISCOVERY_SECRET" "$DP_SERIAL" "${DP_MODEL:-}" > "$TMP"
chmod 600 "$TMP"; chown root:root "$TMP" 2>/dev/null || true
mv "$TMP" "$KEY"
echo "✓ wrote $KEY (mode 600). Restart meveic-monitor to apply."
