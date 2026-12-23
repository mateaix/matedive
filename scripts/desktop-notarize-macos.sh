#!/usr/bin/env bash
#
# Notarize, staple, and Gatekeeper-verify MateDive macOS release artifacts.
#
# Authentication modes (checked in order):
#   1. APPLE_NOTARY_PROFILE (recommended: `xcrun notarytool store-credentials`; avoids argv passwords)
#   2. APPLE_API_KEY + APPLE_API_ISSUER + APPLE_API_KEY_PATH (App Store Connect API key)
#   3. APPLE_ID + (APPLE_PASSWORD | APPLE_APP_SPECIFIC_PASSWORD) + APPLE_TEAM_ID
#      (Note: passes password via CLI argv to notarytool; prefer Mode 1 or 2 for shared hosts.)
#
# Usage:
#   bash scripts/desktop-notarize-macos.sh target/release/bundle/macos/MateDive.app
#   bash scripts/desktop-notarize-macos.sh path/to/MateDive_0.1.0_aarch64.dmg

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
ENV_FILE="$ROOT_DIR/apps/desktop/.env"

TMP_DIRS=()
cleanup() {
  local d
  for d in ${TMP_DIRS[@]+"${TMP_DIRS[@]}"}; do
    [[ -n "$d" && -e "$d" ]] && rm -rf "$d" || true
  done
}
trap cleanup EXIT

usage() {
  cat <<'EOF'
Usage: scripts/desktop-notarize-macos.sh [options] <artifact...>

Arguments:
  artifact   One or more .app, .dmg, or .zip paths to notarize and verify.

Options:
  -h, --help Show this help message.

Environment variables (allowlisted auto-load from apps/desktop/.env if present):
  1. APPLE_NOTARY_PROFILE="matedive-notarize"              # recommended
  2. APPLE_API_KEY="KEY_ID"
     APPLE_API_ISSUER="ISSUER_UUID"
     APPLE_API_KEY_PATH="/path/to/AuthKey_KEY_ID.p8"
  3. APPLE_ID="you@example.com"
     APPLE_PASSWORD="xxxx-xxxx-xxxx-xxxx"                  # or APPLE_APP_SPECIFIC_PASSWORD
     APPLE_TEAM_ID="TEAMID1234"                            # optional if local cert exists
EOF
}

TARGETS=()
for arg in "$@"; do
  case "$arg" in
    -h|--help)
      usage
      exit 0
      ;;
    *)
      TARGETS+=("$arg")
      ;;
  esac
done

if [[ "${#TARGETS[@]}" -eq 0 ]]; then
  echo "[notarize] ERROR: Specify at least one .app, .dmg, or .zip artifact." >&2
  usage >&2
  exit 1
fi

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "[notarize] ERROR: macOS notarization requires a Darwin host." >&2
  exit 1
fi

for tool in codesign xcrun ditto spctl python3 mktemp stat grep; do
  command -v "$tool" >/dev/null 2>&1 || { echo "[notarize] ERROR: Missing required tool: $tool" >&2; exit 1; }
done

is_allowed_env_key() {
  case "$1" in
    APPLE_SIGNING_IDENTITY|APPLE_CERTIFICATE|APPLE_CERTIFICATE_PASSWORD|\
    APPLE_NOTARY_PROFILE|APPLE_API_KEY|APPLE_API_ISSUER|APPLE_API_KEY_PATH|\
    APPLE_ID|APPLE_PASSWORD|APPLE_APP_SPECIFIC_PASSWORD|APPLE_TEAM_ID|\
    TAURI_SIGNING_PRIVATE_KEY|TAURI_SIGNING_PRIVATE_KEY_PATH|TAURI_SIGNING_PRIVATE_KEY_PASSWORD|\
    GH_TOKEN)
      return 0
      ;;
    *)
      return 1
      ;;
  esac
}

load_env_file() {
  local file="$1"
  [[ -f "$file" ]] || return 0
  local mode
  mode="$(stat -f '%Lp' "$file" 2>/dev/null || echo "")"
  if [[ -n "$mode" && "$mode" != "600" && "$mode" != "400" ]]; then
    echo "[notarize] ERROR: $file has overly permissive mode $mode (expected 600 or 400)." >&2
    exit 1
  fi
  while IFS= read -r raw_line || [[ -n "$raw_line" ]]; do
    local line="${raw_line#"${raw_line%%[![:space:]]*}"}"
    [[ -z "$line" || "$line" == \#* ]] && continue
    [[ "$line" == export\ * ]] && line="${line#export }"
    if [[ "$line" =~ ^([A-Za-z_][A-Za-z0-9_]*)=(.*)$ ]]; then
      local key="${BASH_REMATCH[1]}"
      local val="${BASH_REMATCH[2]}"
      if ! is_allowed_env_key "$key"; then
        continue
      fi
      # Trim leading and trailing whitespace around unquoted value.
      val="${val#"${val%%[![:space:]]*}"}"
      val="${val%"${val##*[![:space:]]}"}"
      if [[ "$val" == \"*\" && "${#val}" -ge 2 ]]; then
        val="${val#\"}"
        val="${val%\"}"
        val="${val//\$HOME/$HOME}"
        val="${val//\$\{HOME\}/$HOME}"
      elif [[ "$val" == \'*\' && "${#val}" -ge 2 ]]; then
        val="${val#\'}"
        val="${val%\'}"
      else
        val="${val%%[[:space:]]#*}"
        val="${val%"${val##*[![:space:]]}"}"
        val="${val//\$HOME/$HOME}"
        val="${val//\$\{HOME\}/$HOME}"
      fi
      if [[ -z "${!key+x}" && -n "$val" ]]; then
        export "$key=$val"
      fi
    fi
  done < "$file"
}

load_env_file "$ENV_FILE"

verify_developer_id_signature() {
  local target="$1"
  local kind="$2" # app | dmg
  if [[ "$kind" == "app" ]]; then
    codesign --verify --deep --strict --verbose=2 "$target"
  else
    codesign --verify --strict --verbose=2 "$target"
  fi
  local sig_info
  sig_info="$(codesign -dvv "$target" 2>&1)"
  printf '%s\n' "$sig_info" | grep -E '^(Identifier=|Authority=|Timestamp=|Runtime Version=|CodeDirectory.*flags=|TeamIdentifier=)' || true
  if ! printf '%s\n' "$sig_info" | grep -Eq '^Authority=Developer ID Application: '; then
    echo "[notarize] ERROR: $target is NOT signed with Developer ID Application!" >&2
    return 1
  fi
  if [[ "$kind" == "app" ]] && ! printf '%s\n' "$sig_info" | grep -Eq '^CodeDirectory .*flags=.*\(runtime\)'; then
    echo "[notarize] ERROR: $target is missing Hardened Runtime flag!" >&2
    return 1
  fi
  if ! printf '%s\n' "$sig_info" | grep -Eq '^Timestamp=.+' || printf '%s\n' "$sig_info" | grep -Fxq 'Timestamp=none'; then
    echo "[notarize] ERROR: $target is missing a valid secure timestamp!" >&2
    return 1
  fi
  if ! printf '%s\n' "$sig_info" | grep -Eq '^TeamIdentifier=[A-Z0-9]{10}$'; then
    echo "[notarize] ERROR: $target is missing a valid 10-char TeamIdentifier!" >&2
    return 1
  fi
}

# Resolve authentication arguments
AUTH_ARGS=()
AUTH_DESC=""
if [[ -n "${APPLE_NOTARY_PROFILE:-}" ]]; then
  AUTH_ARGS=(--keychain-profile "$APPLE_NOTARY_PROFILE")
  AUTH_DESC="keychain profile ($APPLE_NOTARY_PROFILE)"
elif [[ -n "${APPLE_API_KEY:-}" && -n "${APPLE_API_ISSUER:-}" && -n "${APPLE_API_KEY_PATH:-}" ]]; then
  if [[ ! -f "$APPLE_API_KEY_PATH" ]]; then
    echo "[notarize] ERROR: APPLE_API_KEY_PATH does not exist: $APPLE_API_KEY_PATH" >&2
    exit 1
  fi
  AUTH_ARGS=(--key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER")
  AUTH_DESC="App Store Connect API Key ($APPLE_API_KEY)"
else
  APPLE_PASS="${APPLE_PASSWORD:-${APPLE_APP_SPECIFIC_PASSWORD:-}}"
  TEAM_ID="${APPLE_TEAM_ID:-}"
  if [[ -n "${APPLE_ID:-}" && -n "$APPLE_PASS" ]]; then
    if [[ -z "$TEAM_ID" ]]; then
      local_ident="$(security find-identity -v -p codesigning 2>/dev/null | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -n 1 || true)"
      if [[ "$local_ident" =~ \(([A-Z0-9]{10})\)$ ]]; then
        TEAM_ID="${BASH_REMATCH[1]}"
        echo "[notarize] Auto-detected APPLE_TEAM_ID=$TEAM_ID from local certificate."
      fi
    fi
    if [[ -z "$TEAM_ID" ]]; then
      echo "[notarize] ERROR: APPLE_TEAM_ID is required when using APPLE_ID authentication." >&2
      exit 1
    fi
    AUTH_ARGS=(--apple-id "$APPLE_ID" --password "$APPLE_PASS" --team-id "$TEAM_ID")
    AUTH_DESC="Apple ID ($APPLE_ID / team $TEAM_ID)"
  fi
fi

if [[ "${#AUTH_ARGS[@]}" -eq 0 ]]; then
  echo "[notarize] ERROR: Missing Apple notarization credentials." >&2
  echo "  Configure apps/desktop/.env (see apps/desktop/.env.example)." >&2
  exit 1
fi

echo "[notarize] Using authentication: $AUTH_DESC"

submit_and_check() {
  local submit_file="$1"
  local tmp_dir out_file err_file json_out err_out rc
  tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/matedive-notary-out.XXXXXX")"
  chmod 700 "$tmp_dir"
  TMP_DIRS+=("$tmp_dir")
  out_file="$tmp_dir/stdout.json"
  err_file="$tmp_dir/stderr.log"

  echo "[notarize] Submitting: $submit_file"
  set +e
  xcrun notarytool submit "$submit_file" "${AUTH_ARGS[@]}" --wait --output-format json >"$out_file" 2>"$err_file"
  rc=$?
  set -e

  json_out="$(cat "$out_file")"
  err_out="$(cat "$err_file")"
  [[ -n "$json_out" ]] && printf '%s\n' "$json_out"
  [[ -n "$err_out" ]] && printf '%s\n' "$err_out" >&2

  local sub_id status
  sub_id="$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1], encoding="utf-8")); print(d.get("id",""))' "$out_file" 2>/dev/null || true)"
  status="$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1], encoding="utf-8")); print(d.get("status",""))' "$out_file" 2>/dev/null || true)"

  if [[ "$rc" -ne 0 || "$status" != "Accepted" ]]; then
    echo "[notarize] ERROR: Notarization failed (exit=$rc, status=${status:-unknown})." >&2
    if [[ -n "$sub_id" ]]; then
      echo "[notarize] Inspect Apple's log with:" >&2
      echo "  xcrun notarytool log \"$sub_id\" <auth-flags>" >&2
    fi
    return 1
  fi
  echo "[notarize] Accepted (submission id: ${sub_id:-unknown})."
}

for target in "${TARGETS[@]}"; do
  if [[ ! -e "$target" ]]; then
    echo "[notarize] ERROR: Target does not exist: $target" >&2
    exit 1
  fi
  case "$target" in
    *.dmg)
      echo "[notarize] === DMG: $target ==="
      verify_developer_id_signature "$target" dmg
      submit_and_check "$target"
      echo "[notarize] Stapling ticket to DMG..."
      xcrun stapler staple "$target"
      xcrun stapler validate "$target"
      echo "[notarize] Gatekeeper check (spctl)..."
      spctl --assess --type open --context context:primary-signature --verbose=4 "$target"
      ;;
    *.app)
      echo "[notarize] === APP: $target ==="
      verify_developer_id_signature "$target" app
      tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/matedive-desktop-notarize.XXXXXX")"
      chmod 700 "$tmp_dir"
      TMP_DIRS+=("$tmp_dir")
      tmp_zip="$tmp_dir/app.zip"
      echo "[notarize] Zipping .app for submission: $tmp_zip"
      ditto -c -k --keepParent "$target" "$tmp_zip"
      submit_and_check "$tmp_zip"
      echo "[notarize] Stapling ticket to APP..."
      xcrun stapler staple "$target"
      xcrun stapler validate "$target"
      echo "[notarize] Gatekeeper check (spctl)..."
      spctl --assess --type execute --verbose=4 "$target"
      ;;
    *.zip)
      echo "[notarize] === ZIP: $target ==="
      submit_and_check "$target"
      echo "[notarize] Note: .zip cannot be stapled directly; staple the extracted .app or corresponding .dmg."
      ;;
    *)
      echo "[notarize] ERROR: Unsupported artifact type (expected .app, .dmg, or .zip): $target" >&2
      exit 1
      ;;
  esac
done

echo "[notarize] All targets notarized and verified successfully."
