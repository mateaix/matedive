#!/bin/sh
# MateDive installer (macOS Apple Silicon & Linux x86_64)
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/mateaix/matedive/main/scripts/install.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/mateaix/matedive/main/scripts/install.sh | sh -s -- --dry-run
#
# Environment variables:
#   MATEDIVE_VERSION      Release tag to install (default: v0.1.0; use "latest" to query GitHub Releases)
#   MATEDIVE_INSTALL_DIR  Override install directory
set -eu

REPO="mateaix/matedive"
DEFAULT_VERSION="v0.1.0"
PINNED_TEAM_ID="5C8T5KLB8W"
DRY_RUN=0

usage() {
  cat <<'EOF'
MateDive installer (no sudo required)

Usage:
  install.sh [--dry-run] [--help]

Environment variables:
  MATEDIVE_VERSION      Release tag (default: v0.1.0, or "latest")
  MATEDIVE_INSTALL_DIR  Custom install directory
                        macOS default: /Applications (or ~/Applications if not writable)
                        Linux default: ~/.local/bin
EOF
}

say() {
  printf '[matedive-install] %s\n' "$1"
}

die() {
  printf '[matedive-install] ERROR: %s\n' "$1" >&2
  exit 1
}

strip_trailing_slashes() {
  p="$1"
  while [ "$p" != "/" ]; do
    case "$p" in
      */) p="${p%/}" ;;
      *) break ;;
    esac
  done
  printf '%s' "$p"
}

for arg in "$@"; do
  case "$arg" in
    --dry-run) DRY_RUN=1 ;;
    --help|-h) usage; exit 0 ;;
    *) die "Unknown argument: $arg (use --help)" ;;
  esac
done

command -v curl >/dev/null 2>&1 || die "curl is required."

resolve_sha256_tool() {
  if command -v sha256sum >/dev/null 2>&1; then
    printf 'sha256sum'
  elif command -v shasum >/dev/null 2>&1; then
    printf 'shasum -a 256'
  else
    die "A SHA-256 tool (sha256sum or shasum) is required for checksum verification."
  fi
}

validate_version_tag() {
  cand="$1"
  [ -n "$cand" ] || die "MATEDIVE_VERSION must not be empty."
  # Reject any character outside [A-Za-z0-9.-] (including newlines, tabs, slashes, spaces)
  # BEFORE running grep -Eq, because grep validates line-by-line.
  case "$cand" in
    *[![:alnum:].-]*)
      die "Invalid characters in MATEDIVE_VERSION: $cand"
      ;;
  esac
  printf '%s' "$cand" | grep -Eq '^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z]+([.-][0-9A-Za-z]+)*)?$' \
    || die "Invalid MATEDIVE_VERSION format (expected e.g. v0.1.0 or v0.1.0-rc.1): $cand"
}

resolve_version() {
  req="${MATEDIVE_VERSION:-$DEFAULT_VERSION}"
  case "$req" in
    latest)
      latest_json="$(curl -fsSL --proto '=https' --tlsv1.2 -H 'Accept: application/vnd.github+json' \
        "https://api.github.com/repos/${REPO}/releases/latest")" || die "Failed to query latest release."
      tag="$(printf '%s\n' "$latest_json" | sed -n 's/.*"tag_name":[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
      [ -n "$tag" ] || die "Could not parse latest release tag."
      req="$tag"
      ;;
  esac
  validate_version_tag "$req"
  printf '%s' "$req"
}

OS="$(uname -s)"
ARCH="$(uname -m)"
case "$ARCH" in
  arm64|aarch64) NORM_ARCH="arm64" ;;
  x86_64|amd64) NORM_ARCH="x86_64" ;;
  *) NORM_ARCH="$ARCH" ;;
esac

TAG="$(resolve_version)"
VER="${TAG#v}"
BASE_URL="https://github.com/${REPO}/releases/download/${TAG}"
SUMS_URL="${BASE_URL}/SHA256SUMS"

case "${OS}:${NORM_ARCH}" in
  Darwin:arm64)
    PLATFORM="macos-arm64"
    ASSET="MateDive_${VER}_aarch64.app.tar.gz"
    if [ -n "${MATEDIVE_INSTALL_DIR:-}" ]; then
      INSTALL_DIR="$(strip_trailing_slashes "$MATEDIVE_INSTALL_DIR")"
    elif [ -w "/Applications" ]; then
      INSTALL_DIR="/Applications"
    else
      INSTALL_DIR="$(strip_trailing_slashes "${HOME}/Applications")"
    fi
    DEST="${INSTALL_DIR}/MateDive.app"
    ;;
  Darwin:x86_64)
    die "Prebuilt Intel macOS (x86_64) binaries are not published yet. Build from source with cargo/tauri or follow https://github.com/${REPO}/issues/2"
    ;;
  Linux:x86_64)
    PLATFORM="linux-x86_64"
    ASSET="MateDive_${VER}_amd64.AppImage"
    INSTALL_DIR="$(strip_trailing_slashes "${MATEDIVE_INSTALL_DIR:-${HOME}/.local/bin}")"
    DEST="${INSTALL_DIR}/matedive"
    ;;
  MINGW*|MSYS*|CYGWIN*)
    die "On Windows, download MateDive_${VER}_x64_en-US.msi or MateDive_${VER}_x64-setup.exe from https://github.com/${REPO}/releases/tag/${TAG}"
    ;;
  *)
    die "Unsupported platform: ${OS} (${ARCH}). See https://github.com/${REPO}/releases/tag/${TAG}"
    ;;
esac

DEST="$(strip_trailing_slashes "$DEST")"
ASSET_URL="${BASE_URL}/${ASSET}"
SHA_TOOL="$(resolve_sha256_tool)"

say "Version: ${TAG} (${PLATFORM})"
say "Asset:   ${ASSET_URL}"
say "Sums:    ${SUMS_URL}"
say "Target:  ${DEST}"
say "Verify:  ${SHA_TOOL}"

if [ "$DRY_RUN" -eq 1 ]; then
  say "Dry run complete; no files were downloaded or modified."
  exit 0
fi

# Guard against symlinked target directories or destination paths (after stripping trailing '/').
[ ! -L "$INSTALL_DIR" ] || die "Install directory is a symlink; refusing to write: $INSTALL_DIR"
[ ! -L "$DEST" ] || die "Install target is a symlink; refusing to overwrite: $DEST"

TMPDIR_WORK="$(mktemp -d "${TMPDIR:-/tmp}/matedive-install.XXXXXX")"
STAGING_DIR=""
STAGING_PATH=""
BACKUP_DIR=""
BACKUP_PATH=""
SWAP_COMMITTED=0

cleanup() {
  if [ "$SWAP_COMMITTED" -eq 0 ] && [ -n "$BACKUP_PATH" ] && [ -e "$BACKUP_PATH" ] && [ ! -e "$DEST" ]; then
    mv "$BACKUP_PATH" "$DEST" 2>/dev/null || true
    BACKUP_PATH=""
  fi
  if [ -n "$STAGING_PATH" ] && [ -e "$STAGING_PATH" ]; then
    rm -rf "$STAGING_PATH"
    STAGING_PATH=""
  fi
  if [ -n "$STAGING_DIR" ] && [ -d "$STAGING_DIR" ]; then
    rm -rf "$STAGING_DIR"
    STAGING_DIR=""
  fi
  if [ -n "$BACKUP_PATH" ] && [ -e "$BACKUP_PATH" ]; then
    rm -rf "$BACKUP_PATH"
    BACKUP_PATH=""
  fi
  if [ -n "$BACKUP_DIR" ] && [ -d "$BACKUP_DIR" ]; then
    rm -rf "$BACKUP_DIR"
    BACKUP_DIR=""
  fi
  if [ -n "$TMPDIR_WORK" ] && [ -d "$TMPDIR_WORK" ]; then
    rm -rf "$TMPDIR_WORK"
    TMPDIR_WORK=""
  fi
}

trap cleanup EXIT
trap 'trap - EXIT; cleanup; trap - INT; exit 130' INT
trap 'trap - EXIT; cleanup; trap - TERM; exit 143' TERM

say "Downloading SHA256SUMS..."
curl -fsSL --proto '=https' --tlsv1.2 -o "${TMPDIR_WORK}/SHA256SUMS" "$SUMS_URL" \
  || die "Failed to download SHA256SUMS from ${SUMS_URL}"

EXPECTED_HASH="$(awk -v file="$ASSET" '
  {
    sub(/\r$/, "")
    if (NF < 2) next
    name = $2
    sub(/^\*/, "", name)
    sub(/^\.\//, "", name)
    if (name == file) {
      h = tolower($1)
      count++
      if (count == 1) {
        first = h
      } else if (h != first) {
        conflict = 1
        exit 0
      }
    }
  }
  END {
    if (conflict) print "CONFLICT"
    else if (count >= 1) print first
  }
' "${TMPDIR_WORK}/SHA256SUMS")"
if [ "$EXPECTED_HASH" = "CONFLICT" ]; then
  die "Conflicting duplicate SHA256SUMS entries found for ${ASSET}; refusing to install."
fi
[ -n "$EXPECTED_HASH" ] || die "Entry for ${ASSET} not found in SHA256SUMS; refusing to install."
printf '%s' "$EXPECTED_HASH" | grep -Eq '^[0-9a-f]{64}$' \
  || die "Malformed SHA-256 checksum for ${ASSET}; refusing to install."

say "Downloading ${ASSET}..."
curl -fsSL --proto '=https' --tlsv1.2 -o "${TMPDIR_WORK}/${ASSET}" "$ASSET_URL" \
  || die "Failed to download ${ASSET_URL}"

say "Verifying SHA-256 checksum..."
ACTUAL_HASH="$($SHA_TOOL "${TMPDIR_WORK}/${ASSET}" | awk '{ print tolower($1) }')"
if [ "$ACTUAL_HASH" != "$EXPECTED_HASH" ]; then
  die "SHA-256 mismatch for ${ASSET}! Expected ${EXPECTED_HASH}, got ${ACTUAL_HASH}. Aborting."
fi
say "Checksum verified (${ACTUAL_HASH})."

mkdir -p "$INSTALL_DIR"
[ ! -L "$INSTALL_DIR" ] || die "Install directory became a symlink; aborting."
[ ! -L "$DEST" ] || die "Install target became a symlink; aborting."

case "$PLATFORM" in
  macos-arm64)
    CODESIGN_BIN="/usr/bin/codesign"
    if [ ! -x "$CODESIGN_BIN" ]; then
      CODESIGN_BIN="$(command -v codesign 2>/dev/null || true)"
    fi
    [ -n "$CODESIGN_BIN" ] && [ -x "$CODESIGN_BIN" ] \
      || die "codesign is required on macOS to verify the application signature; aborting."

    EXTRACT_DIR="${TMPDIR_WORK}/extract"
    mkdir -p "$EXTRACT_DIR"
    tar -xzf "${TMPDIR_WORK}/${ASSET}" -C "$EXTRACT_DIR"
    APP_SRC="${EXTRACT_DIR}/MateDive.app"
    [ ! -L "$APP_SRC" ] || die "Archive contained a symlinked MateDive.app; aborting."
    [ -d "$APP_SRC" ] || die "Archive did not contain MateDive.app."

    say "Verifying macOS Developer ID signature..."
    "$CODESIGN_BIN" --verify --deep --strict "$APP_SRC" \
      || die "macOS code signature verification failed; aborting."
    SIG_INFO="$("$CODESIGN_BIN" -dv --verbose=2 "$APP_SRC" 2>&1)" \
      || die "Failed to inspect macOS code signature; aborting."
    printf '%s\n' "$SIG_INFO" | grep -q '^Authority=Developer ID Application:' \
      || die "Expected a Developer ID Application signature; aborting."
    printf '%s\n' "$SIG_INFO" | grep -q "^TeamIdentifier=${PINNED_TEAM_ID}$" \
      || die "Unexpected macOS signing TeamIdentifier (expected ${PINNED_TEAM_ID}); aborting."
    if [ -x "/usr/sbin/spctl" ]; then
      /usr/sbin/spctl --assess --type exec "$APP_SRC" \
        || die "macOS Gatekeeper (spctl) assessment failed; aborting."
    else
      die "spctl is required on macOS to verify Gatekeeper notarization; aborting."
    fi
    say "Signature and Gatekeeper verification passed (TeamIdentifier=${PINNED_TEAM_ID})."

    STAGING_DIR="$(mktemp -d "${INSTALL_DIR}/.MateDive.staging.XXXXXX")"
    STAGING_PATH="${STAGING_DIR}/MateDive.app"
    mv "$APP_SRC" "$STAGING_PATH"
    if [ -e "$DEST" ]; then
      BACKUP_DIR="$(mktemp -d "${INSTALL_DIR}/.MateDive.backup.XXXXXX")"
      BACKUP_PATH="${BACKUP_DIR}/MateDive.app"
      mv "$DEST" "$BACKUP_PATH"
    fi
    if ! mv "$STAGING_PATH" "$DEST"; then
      if [ -n "$BACKUP_PATH" ] && [ -e "$BACKUP_PATH" ] && [ ! -e "$DEST" ]; then
        mv "$BACKUP_PATH" "$DEST" || true
        BACKUP_PATH=""
      fi
      rm -rf "$STAGING_DIR"
      [ -z "${BACKUP_DIR:-}" ] || rm -rf "$BACKUP_DIR"
      STAGING_PATH=""
      die "Failed to move staged MateDive.app into ${DEST}."
    fi
    SWAP_COMMITTED=1
    rm -rf "$STAGING_DIR"
    STAGING_PATH=""
    if [ -n "${BACKUP_DIR:-}" ] && [ -d "$BACKUP_DIR" ]; then
      rm -rf "$BACKUP_DIR"
    fi
    BACKUP_PATH=""
    say "Installed MateDive to ${DEST}"
    say "Launch from Spotlight or run: open -a \"${DEST}\""
    ;;
  linux-x86_64)
    [ ! -d "$DEST" ] || die "Install target is an existing directory; refusing to overwrite: $DEST"
    STAGING_PATH="$(mktemp "${INSTALL_DIR}/.matedive.staging.XXXXXX")"
    cp "${TMPDIR_WORK}/${ASSET}" "$STAGING_PATH"
    chmod 0755 "$STAGING_PATH"
    mv -f "$STAGING_PATH" "$DEST"
    SWAP_COMMITTED=1
    STAGING_PATH=""
    say "Installed MateDive AppImage to ${DEST}"
    case ":${PATH}:" in
      *":${INSTALL_DIR}:"*) ;;
      *) say "Note: add ${INSTALL_DIR} to your PATH to run 'matedive' directly." ;;
    esac
    ;;
esac
