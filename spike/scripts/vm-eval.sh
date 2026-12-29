#!/usr/bin/env bash
# Run the eval inside a disposable clone of a prepared Tart macOS VM (default: mydive-golden).
# The VM's tart-guest-agent already holds Accessibility, Screen Recording and PostEvent, so input
# works without touching the host. Ollama on the host is reachable from the VM network only,
# through scripts/vm_ollama_proxy.py, for the duration of the run.
# Usage: scripts/vm-eval.sh [eval args...]   e.g. scripts/vm-eval.sh --provider ollama --model glm-5.4:cloud
#        MYDIVE_BIN=../target/release/mydive scripts/vm-eval.sh --agent-bin /Users/admin/bin/mydive ...
#        ANTHROPIC_API_KEY=... scripts/vm-eval.sh --provider claude
#        scripts/vm-eval-key.sh GEMINI_API_KEY --agent-bin /Users/admin/bin/mydive --provider google
set -euo pipefail
cd "$(dirname "$0")/.."
GOLDEN=${GOLDEN:-mydive-golden}
RUN=mydive-run-$$
HOST_IP=192.168.64.1

PROXY=
cleanup() {
  [ -n "$PROXY" ] && kill "$PROXY" 2>/dev/null || true
  tart stop "$RUN" >/dev/null 2>&1 || true
  tart delete "$RUN" >/dev/null 2>&1 || true
}
trap cleanup EXIT

tart clone "$GOLDEN" "$RUN"
# Tart shares the clipboard with this Mac by default: what the agent copies in the VM would replace
# the developer's, and theirs would be in reach of the model.
tart run "$RUN" --no-clipboard >/dev/null 2>&1 &
for _ in $(seq 1 60); do tart exec "$RUN" true 2>/dev/null && break; sleep 3; done
# The host side of the VM network (bridge with 192.168.64.1) exists only while a VM runs.
# It can take a few seconds to get its address: retry until the VM reaches Ollama.
# While another run's proxy holds the port the VM goes through that one, and ours takes over when
# it ends (the end of one run once cut the other off, experiments section 73).
REACHED=
for _ in $(seq 1 15); do
  python3 -I scripts/vm_ollama_proxy.py 2>/dev/null & P=$!
  sleep 2
  if tart exec "$RUN" sh -c "curl -s -m 5 http://$HOST_IP:11434/api/version >/dev/null"; then
    REACHED=1
    kill -0 "$P" 2>/dev/null && PROXY=$P
    break
  fi
  kill "$P" 2>/dev/null || true
done
[ -n "$REACHED" ] || { echo "VM cannot reach Ollama"; exit 1; }

# Ship the current spike source (deps are already installed in the golden image).
tar --exclude .venv --exclude runs --exclude .ruff_cache --exclude __pycache__ -czf - . \
  | tart exec -i "$RUN" sh -c 'tar -xzf - -C ~/mydive-spike'

# The Rust agent, when measuring it (MYDIVE_BIN=../target/release/mydive, then --agent-bin
# /Users/admin/bin/mydive in the eval args).
if [ -n "${MYDIVE_BIN:-}" ]; then
  tart exec -i "$RUN" sh -c 'mkdir -p ~/bin && cat > ~/bin/mydive && chmod +x ~/bin/mydive' < "$MYDIVE_BIN"
fi

# The API keys (if any) travel on stdin: they never land on the VM disk or in a process argument
# list. ANTHROPIC_API_KEY for the spike's Claude and the Rust agent's anthropic provider,
# GEMINI_API_KEY for its google provider, OPENROUTER_API_KEY for openrouter.
printf '%s\n%s\n%s\n' "${ANTHROPIC_API_KEY:-}" "${GEMINI_API_KEY:-}" "${OPENROUTER_API_KEY:-}" \
  | tart exec -i "$RUN" sh -c "read -r K; read -r G; read -r O; \
  [ -n \"\$K\" ] && export ANTHROPIC_API_KEY=\"\$K\"; [ -n \"\$G\" ] && export GEMINI_API_KEY=\"\$G\"; \
  [ -n \"\$O\" ] && export OPENROUTER_API_KEY=\"\$O\"; \
  cd ~/mydive-spike && PYTHONUNBUFFERED=1 .venv/bin/mydive-spike eval --no-manual --reset-apps \
  --ollama-host http://$HOST_IP:11434 --confirm none --takeover off --countdown 0 $* </dev/null"

mkdir -p runs
tart exec "$RUN" sh -c 'cd ~/mydive-spike && tar -czf - runs' | tar -xzf - -C .
echo "logs copied to $(pwd)/runs"
