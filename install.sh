#!/usr/bin/env bash
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="${HOME}/.local/bin"
CFG_ROOT="${XDG_CONFIG_HOME:-${HOME}/.config}"
ZSH_CONF_DIR="${CFG_ROOT}/zsh"
UNIT_DIR="${CFG_ROOT}/systemd/user"
ZSHRC="${ZDOTDIR:-${HOME}}/.zshrc"
UID_NUM="$(id -u)"

usage() {
  cat <<'EOF'
Usage: ./install.sh [--uninstall | --help]

Options:
  (none)       Build release binary, install plugin/service, and add loader to $ZDOTDIR/.zshrc or ~/.zshrc
  --uninstall  Stop daemon, remove binary/plugin/service, and remove loader block from .zshrc
  -h, --help   Show this help message
EOF
}

uninstall_all() {
  if [[ "$(uname -s)" == "Linux" ]] && command -v systemctl >/dev/null 2>&1; then
    if systemctl --user show-environment >/dev/null 2>&1; then
      systemctl --user disable --now zsh-suggestd.service >/dev/null 2>&1 || true
      rm -f "${UNIT_DIR}/zsh-suggestd.service"
      systemctl --user daemon-reload >/dev/null 2>&1 || true
      echo "Removed systemd user service: zsh-suggestd.service"
    fi
  fi

  if command -v pkill >/dev/null 2>&1; then
    pkill -u "${UID_NUM}" -f '[z]sh-suggestd daemon' >/dev/null 2>&1 || true
  fi

  rm -f "/tmp/zsh-suggestd-${UID_NUM}/daemon.sock" \
        "/tmp/zsh-suggestd-${UID_NUM}.sock"
  rmdir "/tmp/zsh-suggestd-${UID_NUM}/.autostart.lock" 2>/dev/null || true
  rmdir "/tmp/zsh-suggestd-${UID_NUM}" 2>/dev/null || true
  if [[ -n "${XDG_RUNTIME_DIR:-}" ]]; then
    rm -f "${XDG_RUNTIME_DIR%/}/zsh-suggestd.sock"
  fi

  rm -f "${BIN_DIR}/zsh-suggestd" "${ZSH_CONF_DIR}/zsh-suggestd.zsh"
  echo "Removed ${BIN_DIR}/zsh-suggestd and ${ZSH_CONF_DIR}/zsh-suggestd.zsh"

  if [[ -f "${ZSHRC}" ]] && grep -q '^# BEGIN zsh-suggestd$' "${ZSHRC}"; then
    local bak tmp
    bak="${ZSHRC}.zsh-suggestd.bak.$(date +%Y%m%d%H%M%S)"
    cp "${ZSHRC}" "${bak}"
    tmp="$(mktemp "${ZSHRC}.tmp.XXXXXX")"
    awk '
      /^# BEGIN zsh-suggestd$/ { skip = 1; next }
      /^# END zsh-suggestd$/   { skip = 0; next }
      !skip { print }
    ' "${ZSHRC}" > "${tmp}"
    mv "${tmp}" "${ZSHRC}"
    echo "Removed zsh-suggestd block from ${ZSHRC} (backup: ${bak})"
  fi

  echo ""
  echo "Uninstall complete."
  echo "Optional user data directories (kept): ~/.cache/zsh-suggestd ~/.config/zsh-suggestd"
}

ACTION="install"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --uninstall)
      ACTION="uninstall"
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [[ "${ACTION}" == "uninstall" ]]; then
  uninstall_all
  exit 0
fi

if ! command -v cargo >/dev/null 2>&1; then
  echo "Error: cargo (Rust toolchain) is required. Install from https://rustup.rs" >&2
  exit 1
fi

if ! command -v zsh >/dev/null 2>&1; then
  echo "Error: zsh is required." >&2
  exit 1
fi

echo "Building zsh-suggestd (release)..."
(cd "${REPO_DIR}" && cargo build --release)

mkdir -p "${BIN_DIR}" "${ZSH_CONF_DIR}"
install -m 755 "${REPO_DIR}/target/release/zsh-suggestd" "${BIN_DIR}/zsh-suggestd"
install -m 644 "${REPO_DIR}/contrib/zsh-suggestd.zsh" "${ZSH_CONF_DIR}/zsh-suggestd.zsh"

echo "Installed binary -> ${BIN_DIR}/zsh-suggestd"
echo "Installed Zsh plugin -> ${ZSH_CONF_DIR}/zsh-suggestd.zsh"

SYSTEMD_ACTIVE=0
if [[ "$(uname -s)" == "Linux" ]] && command -v systemctl >/dev/null 2>&1; then
  if systemctl --user show-environment >/dev/null 2>&1; then
    mkdir -p "${UNIT_DIR}"
    install -m 644 "${REPO_DIR}/contrib/zsh-suggestd.service" "${UNIT_DIR}/zsh-suggestd.service"
    systemctl --user daemon-reload
    systemctl --user enable zsh-suggestd.service
    systemctl --user restart zsh-suggestd.service || true
    SYSTEMD_ACTIVE=1
    echo "Enabled systemd user service: zsh-suggestd.service"
  fi
fi

if [[ "${SYSTEMD_ACTIVE}" -eq 0 ]] && command -v pkill >/dev/null 2>&1; then
  # Stop any older running daemon so next shell auto-starts the newly installed binary
  pkill -u "${UID_NUM}" -f '[z]sh-suggestd daemon' >/dev/null 2>&1 || true
fi

mkdir -p "$(dirname "${ZSHRC}")"
if [[ -f "${ZSHRC}" ]] && grep -q '^# BEGIN zsh-suggestd$' "${ZSHRC}"; then
  echo "Existing zsh-suggestd block already present in ${ZSHRC}"
else
  if [[ -f "${ZSHRC}" ]]; then
    cp "${ZSHRC}" "${ZSHRC}.zsh-suggestd.bak.$(date +%Y%m%d%H%M%S)"
  fi
  cat >> "${ZSHRC}" <<'EOF'

# BEGIN zsh-suggestd
export PATH="$HOME/.local/bin:$PATH"
[[ -r "${XDG_CONFIG_HOME:-$HOME/.config}/zsh/zsh-suggestd.zsh" ]] && source "${XDG_CONFIG_HOME:-$HOME/.config}/zsh/zsh-suggestd.zsh"
# END zsh-suggestd
EOF
  echo "Added zsh-suggestd loader block to ${ZSHRC}"
fi

echo ""
echo "Done! Start a new Zsh session (or run: source \"${ZSH_CONF_DIR}/zsh-suggestd.zsh\")"
echo "Press Ctrl+Space to open the Command Builder TUI, or Ctrl+A inside it for AI mode."
