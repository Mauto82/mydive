#!/usr/bin/env bash
# Asks for an API key without showing it, then runs vm-eval.sh with it in the environment: the key
# is never typed on a command line, so it stays out of the shell history and of `ps`.
# Usage: scripts/vm-eval-key.sh GEMINI_API_KEY [vm-eval.sh args...]
set -euo pipefail
NAME=${1:?the variable to set, e.g. GEMINI_API_KEY}
shift
case "$NAME" in
  ANTHROPIC_API_KEY | GEMINI_API_KEY | OPENROUTER_API_KEY) ;;
  *) echo "unknown key variable: $NAME" >&2; exit 2 ;;
esac
read -r -s -p "$NAME (not shown): " KEY
echo
[ -n "$KEY" ] || { echo "no key given" >&2; exit 2; }
export "$NAME=$KEY"
exec "$(dirname "$0")/vm-eval.sh" "$@"
