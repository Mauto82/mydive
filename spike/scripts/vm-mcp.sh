#!/usr/bin/env bash
# A VM for driving mydive over MCP from Claude Code: a clone of mydive-golden (made once, then
# reused), started with its window visible, with the current release binary in ~/bin/mydive.
# Register it once:
#   claude mcp add mydive -- tart exec -i mydive-claude sh -c 'exec ~/bin/mydive mcp --no-delegate --confirm none 2>/tmp/mcp.err'
# Usage: spike/scripts/vm-mcp.sh          start (or refresh the binary in) the VM
#        spike/scripts/vm-mcp.sh stop     stop it
#        spike/scripts/vm-mcp.sh reset    delete it; the next start clones golden again
# MCP_VM names another clone (mydive-media for the blog recordings); MCP_DISPLAY sets its
# resolution when it is cloned, e.g. MCP_DISPLAY=1920x1080px (without px Tart reads points).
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
if ! tart list | awk '{print $2}' | grep -qx "$VM"; then
  tart clone "$GOLDEN" "$VM"
  [ -z "${MCP_DISPLAY:-}" ] || tart set "$VM" --display "$MCP_DISPLAY" --no-display-refit
fi
if ! tart exec "$VM" true 2>/dev/null; then
  # Without --no-clipboard the VM and this Mac share one clipboard.
  (tart run "$VM" --no-clipboard >/dev/null 2>&1 &)
  for _ in $(seq 1 60); do tart exec "$VM" true 2>/dev/null && break; sleep 3; done
fi
tart exec "$VM" sh -c 'mkdir -p ~/bin'
# The golden image remembers an edited typetest.txt, and TextEdit reopened it at every launch:
# in the app run of experiments section 19 the model typed into it instead of a new document.
# The evals turn window restoration off per task (reset_apps in the spike); do the same here.
tart exec "$VM" sh -c 'for a in TextEdit Safari Calculator SystemSettings Maps Preview Notes Reminders; do
  defaults write com.apple.$a ApplePersistenceIgnoreState -bool true; done'
tart exec -i "$VM" sh -c 'cat > ~/bin/mydive && chmod +x ~/bin/mydive' < "$BIN"
tart exec "$VM" sh -c '~/bin/mydive --version'
echo "$VM ready"
