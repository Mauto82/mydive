#!/usr/bin/env bash
# A VM for driving mydive over MCP from Claude Code: a clone of mydive-golden (made once, then
# reused), started with its window visible, with the current release binary in ~/bin/mydive.
# Register it once:
#   claude mcp add mydive -- tart exec -i mydive-claude sh -c 'exec ~/bin/mydive mcp --no-delegate --confirm none 2>/tmp/mcp.err'
# Usage: spike/scripts/vm-mcp.sh          start (or refresh the binary in) the VM
#        spike/scripts/vm-mcp.sh stop     stop it
#        spike/scripts/vm-mcp.sh reset    delete it; the next start clones golden again
set -euo pipefail
cd "$(dirname "$0")/../.."
VM=${MCP_VM:-mydive-claude}
GOLDEN=${GOLDEN:-mydive-golden}
BIN=${MYDIVE_BIN:-target/release/mydive}

case "${1:-start}" in
  stop) tart stop "$VM"; exit ;;
  reset) tart stop "$VM" 2>/dev/null || true; tart delete "$VM"; exit ;;
esac

[ -x "$BIN" ] || { echo "no $BIN: run make cli first"; exit 1; }
tart list | awk '{print $2}' | grep -qx "$VM" || tart clone "$GOLDEN" "$VM"
if ! tart exec "$VM" true 2>/dev/null; then
  (tart run "$VM" >/dev/null 2>&1 &)
  for _ in $(seq 1 60); do tart exec "$VM" true 2>/dev/null && break; sleep 3; done
fi
tart exec "$VM" sh -c 'mkdir -p ~/bin'
tart exec -i "$VM" sh -c 'cat > ~/bin/mydive && chmod +x ~/bin/mydive' < "$BIN"
tart exec "$VM" sh -c '~/bin/mydive --version'
echo "$VM ready"
