#!/usr/bin/env bash
# Minimal, extensible verification entry point for MateDive.
# Add new per-round checks by adding a function and wiring it into `main`.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

TOTAL_START=$SECONDS

step() {
  local label="$1"
  shift
  local start=$SECONDS
  echo "[verify] ==> ${label}"
  "$@"
  echo "[verify] OK  ${label} ($((SECONDS - start))s)"
}

usage() {
  cat <<'EOF'
Usage: ./scripts/verify.sh [--full|--fast|--frontend|--rust|--cross|-h|--help]

  (none), --full  Run all checks: frontend, rust check/test, schemas, CLI, cross-target compile
  --fast          Quick gate: frontend, rust fmt/clippy/Info.plist, CLI smoke
  --frontend      Vitest (incl. 5-locale i18n parity), tsc --noEmit, Vite build
  --rust          xtask check, cargo test --workspace, verify-schemas, CLI smoke & doctor
  --cross         Compile-only cross-target checks for dive-windows & dive-linux
  -h, --help      Show this help
EOF
}

run_frontend() {
  step "frontend (vitest + tsc + vite build)" bash -c 'cd apps/desktop && npm test && npm run build'
}

run_rust_check() {
  step "rust check (fmt + clippy -D warnings + Info.plist)" cargo run -p xtask -- check
}

run_rust_test() {
  step "rust test (--workspace)" cargo test --workspace
}

run_schemas() {
  step "schemas (verify-schemas)" cargo run -p xtask -- verify-schemas
}

run_cli_smoke() {
  step "cli smoke" cargo run -p dive-runtime --bin matedive-cli -- smoke
}

run_cli() {
  run_cli_smoke
  step "cli doctor" cargo run -p dive-runtime --bin matedive-cli -- doctor
}

run_cross() {
  local installed
  installed="$(rustup target list --installed)"

  if grep -qx 'x86_64-pc-windows-msvc' <<<"$installed"; then
    step "cross check dive-windows (compile-only)" \
      cargo check -p dive-windows --target x86_64-pc-windows-msvc
  else
    echo "[verify] [SKIP] x86_64-pc-windows-msvc not installed"
  fi

  if grep -qx 'x86_64-unknown-linux-gnu' <<<"$installed"; then
    step "cross check dive-linux (compile-only)" \
      cargo check -p dive-linux --target x86_64-unknown-linux-gnu
  else
    echo "[verify] [SKIP] x86_64-unknown-linux-gnu not installed"
  fi
}

main() {
  local mode="${1:---full}"
  if [[ $# -gt 1 ]]; then
    usage >&2
    exit 2
  fi

  case "$mode" in
    --full)
      run_frontend
      run_rust_check
      run_rust_test
      run_schemas
      run_cli
      run_cross
      ;;
    --fast)
      run_frontend
      run_rust_check
      run_cli_smoke
      ;;
    --frontend)
      run_frontend
      ;;
    --rust)
      run_rust_check
      run_rust_test
      run_schemas
      run_cli
      ;;
    --cross)
      run_cross
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "[verify] unknown option: $mode" >&2
      usage >&2
      exit 2
      ;;
  esac

  echo "[verify] ALL PASS ($((SECONDS - TOTAL_START))s)"
}

main "$@"
