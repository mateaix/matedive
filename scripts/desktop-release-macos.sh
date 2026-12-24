#!/usr/bin/env bash
#
# Build, formally Developer ID sign (Hardened Runtime + secure timestamp),
# optionally notarize/staple, and optionally install MateDive.app on macOS.
#
# Usage:
#   bash scripts/desktop-release-macos.sh --install
#   bash scripts/desktop-release-macos.sh --bundles app,dmg --require-notarize
#   bash scripts/desktop-release-macos.sh --unsigned --install

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
DESKTOP_DIR="$ROOT_DIR/apps/desktop"
TAURI_DIR="$DESKTOP_DIR/src-tauri"
ENV_FILE="$DESKTOP_DIR/.env"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT_DIR/target}"
BUNDLE_DIR="$TARGET_DIR/release/bundle"

BUNDLES="app"
ALLOW_UNSIGNED=false
SKIP_NOTARIZE=false
REQUIRE_NOTARIZE=false
INSTALL_APP=false

usage() {
  cat <<'EOF'
Usage: scripts/desktop-release-macos.sh [options]

Options:
  --bundles <list>    Comma-separated Tauri bundles: app | dmg | app,dmg (default: app).
  --unsigned          Allow unsigned development build (fails closed by default).
  --skip-notarize     Skip Apple notarization even if credentials are present.
  --require-notarize  Fail if Apple notarization credentials are missing.
  --install           Atomically replace /Applications/MateDive.app with the verified bundle.
  -h, --help          Show this help message.

Environment variables (allowlisted auto-load from apps/desktop/.env if present):
  APPLE_SIGNING_IDENTITY      Optional explicit cert name/SHA-1 (auto-discovered from keychain).
  APPLE_NOTARY_PROFILE        Keychain profile for notarytool (recommended).
  APPLE_API_KEY / APPLE_API_ISSUER / APPLE_API_KEY_PATH
  APPLE_ID / APPLE_PASSWORD (or APPLE_APP_SPECIFIC_PASSWORD) / APPLE_TEAM_ID
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --bundles)
      [[ $# -ge 2 ]] || { echo "[release-mac] ERROR: --bundles requires a value" >&2; exit 1; }
      BUNDLES="$2"
      shift 2
      ;;
    --bundles=*)
      BUNDLES="${1#--bundles=}"
      shift
      ;;
    --unsigned)
      ALLOW_UNSIGNED=true
      shift
      ;;
    --skip-notarize)
      SKIP_NOTARIZE=true
      shift
      ;;
    --require-notarize)
      REQUIRE_NOTARIZE=true
      shift
      ;;
    --install)
      INSTALL_APP=true
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "[release-mac] ERROR: Unknown option: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

case "$BUNDLES" in
  app|dmg|app,dmg|dmg,app) ;;
  *)
    echo "[release-mac] ERROR: Invalid --bundles '$BUNDLES' (expected app, dmg, or app,dmg)" >&2
    exit 1
    ;;
esac

if [[ "$REQUIRE_NOTARIZE" == true && "$ALLOW_UNSIGNED" == true ]]; then
  echo "[release-mac] ERROR: --require-notarize cannot be combined with --unsigned." >&2
  exit 1
fi
if [[ "$REQUIRE_NOTARIZE" == true && "$SKIP_NOTARIZE" == true ]]; then
  echo "[release-mac] ERROR: --require-notarize cannot be combined with --skip-notarize." >&2
  exit 1
fi

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "[release-mac] ERROR: macOS release script requires a Darwin host." >&2
  exit 1
fi

for tool in npm node security codesign ditto shasum xcrun stat grep mktemp; do
  command -v "$tool" >/dev/null 2>&1 || { echo "[release-mac] ERROR: Missing required tool: $tool" >&2; exit 1; }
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
    echo "[release-mac] ERROR: $file has overly permissive mode $mode (expected 600 or 400)." >&2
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

has_notarize_creds() {
  if [[ -n "${APPLE_NOTARY_PROFILE:-}" ]]; then
    return 0
  fi
  if [[ -n "${APPLE_API_KEY:-}" && -n "${APPLE_API_ISSUER:-}" && -n "${APPLE_API_KEY_PATH:-}" ]]; then
    return 0
  fi
  local pass="${APPLE_PASSWORD:-${APPLE_APP_SPECIFIC_PASSWORD:-}}"
  if [[ -n "${APPLE_ID:-}" && -n "$pass" ]]; then
    return 0
  fi
  return 1
}

EXPECTED_IDENTIFIER="$(node -e "const fs=require('fs'); const v=JSON.parse(fs.readFileSync(process.argv[1],'utf8')).identifier; if(!v || typeof v!=='string') process.exit(1); console.log(v);" "$TAURI_DIR/tauri.conf.json")"
EXPECTED_VERSION="$(node -e "const fs=require('fs'); const v=JSON.parse(fs.readFileSync(process.argv[1],'utf8')).version; if(!v || typeof v!=='string') process.exit(1); console.log(v);" "$TAURI_DIR/tauri.conf.json")"

echo "[release-mac] MateDive $EXPECTED_VERSION ($EXPECTED_IDENTIFIER) | bundles=$BUNDLES"

if [[ "$ALLOW_UNSIGNED" == false ]]; then
  if [[ -z "${APPLE_SIGNING_IDENTITY:-}" ]]; then
    APPLE_SIGNING_IDENTITY="$(security find-identity -v -p codesigning 2>/dev/null | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -n 1 || true)"
  fi
  if [[ -n "${APPLE_SIGNING_IDENTITY:-}" ]]; then
    export APPLE_SIGNING_IDENTITY
    echo "[release-mac] Signing identity: $APPLE_SIGNING_IDENTITY"
  elif [[ -n "${APPLE_CERTIFICATE:-}" ]]; then
    echo "[release-mac] Signing mode: CI certificate (APPLE_CERTIFICATE)"
  else
    echo "[release-mac] ERROR: No Developer ID Application certificate found and APPLE_CERTIFICATE is unset." >&2
    echo "  Install your certificate in login keychain or pass --unsigned for dev builds." >&2
    exit 1
  fi
  if [[ "$REQUIRE_NOTARIZE" == true ]] && ! has_notarize_creds; then
    echo "[release-mac] ERROR: --require-notarize set but no Apple notarization credentials found." >&2
    exit 1
  fi
else
  echo "[release-mac] WARNING: --unsigned enabled; artifact will NOT be formally signed."
fi

# Clean previous macOS bundle output so verification never inspects a stale artifact.
rm -rf "$BUNDLE_DIR/macos" "$BUNDLE_DIR/dmg"

echo "[release-mac] Running Tauri build..."
(
  # Unset notarization credentials inside tauri build so we perform a single
  # deterministic sign -> verify -> notarize -> staple -> spctl pass afterward,
  # and defer updater archive creation until AFTER MateDive.app is stapled.
  unset APPLE_ID APPLE_PASSWORD APPLE_APP_SPECIFIC_PASSWORD APPLE_TEAM_ID
  unset APPLE_NOTARY_PROFILE APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH
  if [[ "$ALLOW_UNSIGNED" == true ]]; then
    unset APPLE_SIGNING_IDENTITY APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD
  fi
  npm --prefix "$DESKTOP_DIR" run tauri -- build --bundles "$BUNDLES" \
    --config '{"bundle":{"createUpdaterArtifacts":false}}'
)

APP_PATH="$BUNDLE_DIR/macos/MateDive.app"
if [[ ! -d "$APP_PATH" ]]; then
  echo "[release-mac] ERROR: Expected bundle missing: $APP_PATH" >&2
  exit 1
fi

verify_app_signature() {
  local target_app="$1"
  codesign --verify --deep --strict --verbose=2 "$target_app"
  local sig_info
  sig_info="$(codesign -dvv "$target_app" 2>&1)"
  printf '%s\n' "$sig_info" | grep -E '^(Identifier=|Authority=|Timestamp=|Runtime Version=|CodeDirectory.*flags=|TeamIdentifier=)' || true
  if ! printf '%s\n' "$sig_info" | grep -Eq '^Authority=Developer ID Application: '; then
    echo "[release-mac] ERROR: $target_app is NOT signed with Developer ID Application!" >&2
    return 1
  fi
  if ! printf '%s\n' "$sig_info" | grep -Eq '^CodeDirectory .*flags=.*\(runtime\)'; then
    echo "[release-mac] ERROR: $target_app is missing Hardened Runtime flag!" >&2
    return 1
  fi
  if ! printf '%s\n' "$sig_info" | grep -Eq '^Timestamp=.+' || printf '%s\n' "$sig_info" | grep -Fxq 'Timestamp=none'; then
    echo "[release-mac] ERROR: $target_app is missing a valid secure timestamp!" >&2
    return 1
  fi
  if ! printf '%s\n' "$sig_info" | grep -Fxq "Identifier=${EXPECTED_IDENTIFIER}"; then
    echo "[release-mac] ERROR: $target_app Identifier does not match ${EXPECTED_IDENTIFIER}!" >&2
    return 1
  fi
  if ! printf '%s\n' "$sig_info" | grep -Eq '^TeamIdentifier=[A-Z0-9]{10}$'; then
    echo "[release-mac] ERROR: $target_app is missing a valid 10-char TeamIdentifier!" >&2
    return 1
  fi
}

verify_dmg_signature() {
  local target_dmg="$1"
  codesign --verify --strict --verbose=2 "$target_dmg"
  local sig_info
  sig_info="$(codesign -dvv "$target_dmg" 2>&1)"
  printf '%s\n' "$sig_info" | grep -E '^(Identifier=|Authority=|Timestamp=|TeamIdentifier=)' || true
  if ! printf '%s\n' "$sig_info" | grep -Eq '^Authority=Developer ID Application: '; then
    echo "[release-mac] ERROR: $target_dmg is NOT signed with Developer ID Application!" >&2
    return 1
  fi
  if ! printf '%s\n' "$sig_info" | grep -Eq '^Timestamp=.+' || printf '%s\n' "$sig_info" | grep -Fxq 'Timestamp=none'; then
    echo "[release-mac] ERROR: $target_dmg is missing a valid secure timestamp!" >&2
    return 1
  fi
  if ! printf '%s\n' "$sig_info" | grep -Eq '^TeamIdentifier=[A-Z0-9]{10}$'; then
    echo "[release-mac] ERROR: $target_dmg is missing a valid 10-char TeamIdentifier!" >&2
    return 1
  fi
}

if [[ "$ALLOW_UNSIGNED" == false ]]; then
  echo "[release-mac] Verifying formal signature on $APP_PATH..."
  verify_app_signature "$APP_PATH"

  shopt -s nullglob
  DMG_FILES=("$BUNDLE_DIR/dmg/"*.dmg)
  shopt -u nullglob
  for dmg in ${DMG_FILES[@]+"${DMG_FILES[@]}"}; do
    if [[ -n "${APPLE_SIGNING_IDENTITY:-}" ]]; then
      echo "[release-mac] Signing DMG: $dmg"
      codesign --force --sign "$APPLE_SIGNING_IDENTITY" --timestamp "$dmg"
    fi
    verify_dmg_signature "$dmg"
  done

  MAC_NOTARIZED=false
  if [[ "$SKIP_NOTARIZE" == false ]]; then
    if has_notarize_creds; then
      echo "[release-mac] Notarizing and stapling..."
      NOTARIZE_TARGETS=("$APP_PATH")
      if [[ "${#DMG_FILES[@]}" -gt 0 ]]; then
        NOTARIZE_TARGETS+=(${DMG_FILES[@]+"${DMG_FILES[@]}"})
      fi
      bash "$SCRIPT_DIR/desktop-notarize-macos.sh" "${NOTARIZE_TARGETS[@]}"
      MAC_NOTARIZED=true
    else
      echo "[release-mac] WARN: Developer ID signed, notarization skipped (no credentials in env)."
    fi
  else
    echo "[release-mac] Notarization skipped (--skip-notarize)."
  fi

  # Package & Ed25519-sign macOS updater bundle (.app.tar.gz + .sig) only from a notarized & stapled app.
  UPDATER_KEY_PATH="${TAURI_SIGNING_PRIVATE_KEY_PATH:-}"
  if [[ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" && -z "$UPDATER_KEY_PATH" && -f "$HOME/.tauri/matedive.key" ]]; then
    UPDATER_KEY_PATH="$HOME/.tauri/matedive.key"
  fi
  if [[ "$MAC_NOTARIZED" == true && ( -n "${TAURI_SIGNING_PRIVATE_KEY:-}" || ( -n "$UPDATER_KEY_PATH" && -f "$UPDATER_KEY_PATH" ) ) ]]; then
    ARCH_LABEL="aarch64"
    [[ "$(uname -m)" == "x86_64" ]] && ARCH_LABEL="x64"
    UPDATER_TAR="$BUNDLE_DIR/macos/MateDive_${EXPECTED_VERSION}_${ARCH_LABEL}.app.tar.gz"
    UPDATER_SIG="${UPDATER_TAR}.sig"
    rm -f "$UPDATER_TAR" "$UPDATER_SIG"
    echo "[release-mac] Packaging signed updater archive: $(basename "$UPDATER_TAR")"
    COPYFILE_DISABLE=1 tar -czf "$UPDATER_TAR" -C "$(dirname "$APP_PATH")" "$(basename "$APP_PATH")"
    SIGN_PASS="${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-}"
    if [[ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" ]]; then
      env -u TAURI_SIGNING_PRIVATE_KEY_PATH TAURI_SIGNING_PRIVATE_KEY_PASSWORD="$SIGN_PASS" \
        "$DESKTOP_DIR/node_modules/.bin/tauri" signer sign --app-version "$EXPECTED_VERSION" "$UPDATER_TAR" >/dev/null
    else
      env -u TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD="$SIGN_PASS" \
        "$DESKTOP_DIR/node_modules/.bin/tauri" signer sign --app-version "$EXPECTED_VERSION" -f "$UPDATER_KEY_PATH" "$UPDATER_TAR" >/dev/null
    fi
    if [[ ! -s "$UPDATER_TAR" || ! -s "$UPDATER_SIG" ]]; then
      echo "[release-mac] ERROR: Signed updater archive or .sig missing/empty." >&2
      exit 1
    fi
    echo "[release-mac] Updater archive ready: $(basename "$UPDATER_TAR") + .sig"
  else
    echo "[release-mac] WARN: No Tauri updater signing key found; skipping .app.tar.gz generation."
  fi
fi

if [[ "$INSTALL_APP" == true ]]; then
  echo "[release-mac] Installing atomically to /Applications/MateDive.app..."
  osascript -e 'tell application "MateDive" to quit' >/dev/null 2>&1 || true
  sleep 1
  pkill -f '/Applications/MateDive.app/Contents/MacOS/matedive-desktop' >/dev/null 2>&1 || true
  sleep 1

  stage_dir="$(mktemp -d /Applications/.MateDive.staging.XXXXXX)"
  backup_app=""
  rollback_install() {
    if [[ -n "$backup_app" && -d "$backup_app" && ! -d /Applications/MateDive.app ]]; then
      mv "$backup_app" /Applications/MateDive.app || true
    fi
    [[ -n "$stage_dir" && -d "$stage_dir" ]] && rm -rf "$stage_dir" || true
  }
  trap rollback_install EXIT

  ditto "$APP_PATH" "$stage_dir/MateDive.app"
  src_sha="$(shasum -a 256 "$APP_PATH/Contents/MacOS/matedive-desktop" | awk '{print $1}')"
  dst_sha="$(shasum -a 256 "$stage_dir/MateDive.app/Contents/MacOS/matedive-desktop" | awk '{print $1}')"
  if [[ "$src_sha" != "$dst_sha" ]]; then
    echo "[release-mac] ERROR: SHA-256 mismatch in staging copy ($src_sha != $dst_sha)" >&2
    exit 1
  fi
  if [[ "$ALLOW_UNSIGNED" == false ]]; then
    verify_app_signature "$stage_dir/MateDive.app"
  fi

  if [[ -d /Applications/MateDive.app ]]; then
    backup_app="$stage_dir/MateDive.prev.app"
    mv /Applications/MateDive.app "$backup_app"
  fi
  mv "$stage_dir/MateDive.app" /Applications/MateDive.app
  rm -rf "$stage_dir"
  stage_dir=""
  backup_app=""
  trap - EXIT
  echo "[release-mac] Installed SHA-256 verified: $dst_sha"
fi

echo "[release-mac] Done."
