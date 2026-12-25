#!/bin/sh
set -eu

usage() {
  echo "Usage: $0 <claude-code|codex|opencode|cursor|antigravity> [--dry-run] [--disconnect]" >&2
  exit 2
}

if [ $# -lt 1 ]; then
  usage
fi

HOST="$1"
shift

case "$HOST" in
  claude-code|codex|opencode|cursor|antigravity) ;;
  *)
    echo "Unsupported host: $HOST" >&2
    usage
    ;;
esac

DRY_RUN=0
DISCONNECT=0
while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) DRY_RUN=1 ;;
    --disconnect) DISCONNECT=1 ;;
    -h|--help) usage ;;
    *)
      echo "Unknown flag: $1" >&2
      usage
      ;;
  esac
  shift
done

if [ -n "${MATEDIVE_CLI:-}" ]; then
  if [ ! -f "$MATEDIVE_CLI" ] || [ ! -x "$MATEDIVE_CLI" ]; then
    echo "MATEDIVE_CLI is not an executable file: $MATEDIVE_CLI" >&2
    exit 1
  fi
  BIN="$MATEDIVE_CLI"
elif command -v matedive-cli >/dev/null 2>&1; then
  BIN="$(command -v matedive-cli)"
else
  echo "matedive-cli not found on PATH. Install it or set MATEDIVE_CLI=/path/to/matedive-cli." >&2
  exit 1
fi

set -- connect "$HOST" "--binary=$BIN"
if [ "$DRY_RUN" -eq 1 ]; then
  set -- "$@" --dry-run
fi
if [ "$DISCONNECT" -eq 1 ]; then
  set -- "$@" --disconnect
fi

exec "$BIN" "$@"
