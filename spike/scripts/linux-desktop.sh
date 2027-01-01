#!/usr/bin/env bash
# A throwaway Linux desktop in a container (spike/linux): build myDive for it, test it there, or
# drive it over MCP. Nothing is built or run on this machine's own desktop.
# Usage: spike/scripts/linux-desktop.sh            build the command line, start the desktop with it
#        spike/scripts/linux-desktop.sh test [..]  run the desktop tests (a name runs only those)
#        spike/scripts/linux-desktop.sh mcp [B]    fill a form in browser B (Chromium) over MCP
#        spike/scripts/linux-desktop.sh check      clippy and the crates' own tests on Linux
#        spike/scripts/linux-desktop.sh shot F     save a picture of its screen
#        spike/scripts/linux-desktop.sh exec ..    run a command in its session
#        spike/scripts/linux-desktop.sh stop       remove the container (the build cache stays)
#        spike/scripts/linux-desktop.sh clean      remove the images and the build cache too
# Register it in Claude Code once it is started:
#   claude mcp add mydive-linux -- docker exec -i mydive-linux mydive mcp --no-delegate --confirm none
# LINUX_BOX names another container, SCREEN sets its size (1280x800x24), PROFILE=dev builds faster.
# LINUX_TARGET names another volume to build in: two checkouts at once need one each, since cargo sees
# both at /src and takes what the other one built for its own.
set -euo pipefail
cd "$(dirname "$0")/../.."
BOX=${LINUX_BOX:-mydive-linux}
IMAGE=mydive-linux
OUT=${LINUX_OUT:-target/linux}
TARGET=${LINUX_TARGET:-$IMAGE-target}
PROFILE=${PROFILE:-release}

images() {
  docker build -q -t "$IMAGE-desktop" --target desktop spike/linux >/dev/null
  docker build -q -t "$IMAGE-build" --target build spike/linux >/dev/null
}

# Cargo in the build image, with the source read-only and its own target and registry.
cargo_in_box() {
  docker run --rm -v "$PWD:/src:ro" -v "$TARGET:/target" -v "$IMAGE-cargo:/usr/local/cargo/registry" \
    -e CARGO_TERM_COLOR=never "$IMAGE-build" "$@"
}

up() {
  if [ -z "$(docker ps -q -f "name=^$BOX\$")" ]; then
    docker rm -f "$BOX" >/dev/null 2>&1 || true
    docker run -d --init --name "$BOX" --shm-size 1g -e "SCREEN=${SCREEN:-1280x800x24}" \
      -v "$TARGET:/target:ro" "$IMAGE-desktop" >/dev/null
  fi
  for _ in $(seq 1 100); do
    docker exec "$BOX" xprop -root _NET_SUPPORTING_WM_CHECK 2>/dev/null | grep -q '#' && return
    sleep 0.2
  done
  echo "the desktop did not start:"; docker logs "$BOX"; exit 1
}

case "${1:-start}" in
  start)
    images
    cargo_in_box cargo build --profile "$PROFILE" --locked -p mydive-cli
    up
    docker exec -u root "$BOX" install -m 755 "/target/${PROFILE/dev/debug}/mydive" /usr/local/bin/mydive
    docker exec "$BOX" mydive --version
    echo "$BOX ready" ;;
  test)
    shift
    images
    cargo_in_box sh -c 'cargo test --locked --no-run -p mydive-linux --message-format=json \
      | sed -n "s/.*\"executable\":\"\([^\"]*\)\".*/\1/p" > /target/linux-tests'
    up
    mkdir -p "$OUT"
    docker exec "$BOX" rm -rf /tmp/desktop-test
    status=0
    for bin in $(docker exec "$BOX" cat /target/linux-tests); do
      docker exec -e MYDIVE_DESKTOP_TEST=/tmp/desktop-test "$BOX" "$bin" --ignored --test-threads=1 --nocapture "$@" || status=1
    done
    docker cp -q "$BOX:/tmp/desktop-test/." "$OUT" 2>/dev/null || true
    echo "pictures in $OUT"
    exit $status ;;
  mcp) shift; python3 spike/scripts/linux_mcp_check.py "$BOX" "$@" ;;
  check)
    images
    cargo_in_box sh -c 'cargo clippy --locked --all-targets -p mydive-core -p mydive-linux -p mydive-cli -- -D warnings &&
      cargo test --locked --no-fail-fast -p mydive-core -p mydive-linux -p mydive-mcp -p mydive-cli' ;;
  shot) docker exec "$BOX" sh -c 'mydive doctor --save /tmp/shot >/dev/null; cat /tmp/shot.png' > "$2" ;;
  exec) shift; docker exec -i "$BOX" "$@" ;;
  stop) docker rm -f "$BOX" ;;
  clean)
    docker rm -f "$BOX" 2>/dev/null || true
    docker rmi "$IMAGE-desktop" "$IMAGE-build" 2>/dev/null || true
    docker volume rm "$TARGET" "$IMAGE-cargo" ;;
  *) sed -n '2,17p' "$0"; exit 2 ;;
esac
