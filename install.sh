#!/bin/sh
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
BIN_DIR="${HOME}/.local/bin"
CFG_ROOT="${XDG_CONFIG_HOME:-${HOME}/.config}"
ZSH_CONF_DIR="${CFG_ROOT}/zsh"
BASH_CONF_DIR="${CFG_ROOT}/bash"
FISH_CONF_DIR="${CFG_ROOT}/fish/conf.d"
UNIT_DIR="${CFG_ROOT}/systemd/user"
LAUNCHD_DIR="${HOME}/Library/LaunchAgents"
LAUNCHD_PLIST="${LAUNCHD_DIR}/com.zsh-suggestd.daemon.plist"
ZSHRC="${ZDOTDIR:-${HOME}}/.zshrc"
BASHRC="${HOME}/.bashrc"
UID_NUM=$(id -u)
OS_NAME=$(uname -s)

ACTION="install"
TARGET_SHELL="auto"
INSTALL_SERVICE=1

usage() {
  cat <<'EOF'
Usage: ./install.sh [--shell <auto|zsh|bash|fish>] [--no-service] [--uninstall | --help]

Options:
  --shell <auto|zsh|bash|fish>  Target shell integration (default: auto)
  --no-service                  Do not enable systemd user service / macOS LaunchAgent
  --uninstall                   Stop daemon, remove binary/integrations/service, and clean shell rc blocks
  -h, --help                    Show this help message
EOF
}

remove_rc_block() {
  rc_file="$1"
  [ -f "$rc_file" ] || return 0
  grep -q '^# BEGIN zsh-suggestd$' "$rc_file" || return 0
  bak_file="${rc_file}.zsh-suggestd.bak.$(date +%Y%m%d%H%M%S)"
  cp "$rc_file" "$bak_file"
  tmp_file=$(mktemp "${rc_file}.tmp.XXXXXX")
  awk '
    /^# BEGIN zsh-suggestd$/ { skip = 1; next }
    /^# END zsh-suggestd$/   { skip = 0; next }
    !skip { print }
  ' "$rc_file" > "$tmp_file"
  mv "$tmp_file" "$rc_file"
  printf 'Removed zsh-suggestd block from %s (backup: %s)\n' "$rc_file" "$bak_file"
}

append_rc_block() {
  rc_file="$1"
  block="$2"
  mkdir -p "$(dirname "$rc_file")"
  if [ -f "$rc_file" ] && grep -q '^# BEGIN zsh-suggestd$' "$rc_file"; then
    printf 'Existing zsh-suggestd block already present in %s\n' "$rc_file"
    return 0
  fi
  if [ -f "$rc_file" ]; then
    cp "$rc_file" "${rc_file}.zsh-suggestd.bak.$(date +%Y%m%d%H%M%S)"
  fi
  printf '\n%s\n' "$block" >> "$rc_file"
  printf 'Added zsh-suggestd loader block to %s\n' "$rc_file"
}

uninstall_all() {
  if [ "$OS_NAME" = "Linux" ] && command -v systemctl >/dev/null 2>&1; then
    if systemctl --user show-environment >/dev/null 2>&1; then
      systemctl --user disable --now zsh-suggestd.service >/dev/null 2>&1 || true
      rm -f "${UNIT_DIR}/zsh-suggestd.service"
      systemctl --user daemon-reload >/dev/null 2>&1 || true
      echo "Removed systemd user service: zsh-suggestd.service"
    fi
  fi

  if [ "$OS_NAME" = "Darwin" ] && [ -f "$LAUNCHD_PLIST" ]; then
    if command -v launchctl >/dev/null 2>&1; then
      launchctl bootout "gui/${UID_NUM}" "$LAUNCHD_PLIST" >/dev/null 2>&1 || \
        launchctl unload "$LAUNCHD_PLIST" >/dev/null 2>&1 || true
    fi
    rm -f "$LAUNCHD_PLIST"
    echo "Removed LaunchAgent: ${LAUNCHD_PLIST}"
  fi

  if command -v pkill >/dev/null 2>&1; then
    pkill -u "$UID_NUM" -f '[z]sh-suggestd daemon' >/dev/null 2>&1 || true
  fi

  rm -f "/tmp/zsh-suggestd-${UID_NUM}/daemon.sock" \
        "/tmp/zsh-suggestd-${UID_NUM}.sock"
  rmdir "/tmp/zsh-suggestd-${UID_NUM}/.autostart.lock" 2>/dev/null || true
  rmdir "/tmp/zsh-suggestd-${UID_NUM}" 2>/dev/null || true
  if [ -n "${XDG_RUNTIME_DIR:-}" ]; then
    rm -f "${XDG_RUNTIME_DIR%/}/zsh-suggestd.sock"
  fi

  rm -f "${BIN_DIR}/zsh-suggestd" \
        "${ZSH_CONF_DIR}/zsh-suggestd.zsh" \
        "${BASH_CONF_DIR}/zsh-suggestd.bash" \
        "${FISH_CONF_DIR}/zsh-suggestd.fish"
  printf 'Removed binary and shell integrations from %s\n' "$BIN_DIR"

  remove_rc_block "$ZSHRC"
  remove_rc_block "$BASHRC"

  echo ""
  echo "Uninstall complete."
  echo "Optional user data directories (kept): ~/.cache/zsh-suggestd ~/.config/zsh-suggestd"
}

while [ $# -gt 0 ]; do
  case "$1" in
    --uninstall)
      ACTION="uninstall"
      shift
      ;;
    --no-service)
      INSTALL_SERVICE=0
      shift
      ;;
    --shell)
      [ $# -ge 2 ] || { echo "Error: --shell requires an argument" >&2; exit 2; }
      TARGET_SHELL="$2"
      shift 2
      ;;
    --shell=*)
      TARGET_SHELL="${1#--shell=}"
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'Unknown option: %s\n' "$1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [ "$ACTION" = "uninstall" ]; then
  uninstall_all
  exit 0
fi

if ! command -v cargo >/dev/null 2>&1; then
  echo "Error: cargo (Rust toolchain) is required. Install from https://rustup.rs" >&2
  exit 1
fi

if [ "$TARGET_SHELL" = "auto" ]; then
  if command -v zsh >/dev/null 2>&1; then
    TARGET_SHELL="zsh"
  elif command -v fish >/dev/null 2>&1; then
    TARGET_SHELL="fish"
  elif command -v bash >/dev/null 2>&1; then
    TARGET_SHELL="bash"
  else
    echo "Error: no supported interactive shell (zsh, bash, or fish) found." >&2
    exit 1
  fi
fi

case "$TARGET_SHELL" in
  zsh|bash|fish) ;;
  *)
    printf 'Unsupported --shell value: %s (expected auto, zsh, bash, or fish)\n' "$TARGET_SHELL" >&2
    exit 2
    ;;
esac

echo "Building zsh-suggestd (release)..."
(cd "$SCRIPT_DIR" && cargo build --release)

mkdir -p "$BIN_DIR"
cp "${SCRIPT_DIR}/target/release/zsh-suggestd" "${BIN_DIR}/zsh-suggestd"
chmod 755 "${BIN_DIR}/zsh-suggestd"
printf 'Installed binary -> %s/zsh-suggestd\n' "$BIN_DIR"

case "$TARGET_SHELL" in
  zsh)
    mkdir -p "$ZSH_CONF_DIR"
    cp "${SCRIPT_DIR}/contrib/zsh-suggestd.zsh" "${ZSH_CONF_DIR}/zsh-suggestd.zsh"
    chmod 644 "${ZSH_CONF_DIR}/zsh-suggestd.zsh"
    printf 'Installed Zsh plugin -> %s/zsh-suggestd.zsh\n' "$ZSH_CONF_DIR"
    append_rc_block "$ZSHRC" '# BEGIN zsh-suggestd
export PATH="$HOME/.local/bin:$PATH"
[ -r "${XDG_CONFIG_HOME:-$HOME/.config}/zsh/zsh-suggestd.zsh" ] && . "${XDG_CONFIG_HOME:-$HOME/.config}/zsh/zsh-suggestd.zsh"
# END zsh-suggestd'
    ;;
  bash)
    mkdir -p "$BASH_CONF_DIR"
    cp "${SCRIPT_DIR}/contrib/zsh-suggestd.bash" "${BASH_CONF_DIR}/zsh-suggestd.bash"
    chmod 644 "${BASH_CONF_DIR}/zsh-suggestd.bash"
    printf 'Installed Bash integration -> %s/zsh-suggestd.bash\n' "$BASH_CONF_DIR"
    append_rc_block "$BASHRC" '# BEGIN zsh-suggestd
export PATH="$HOME/.local/bin:$PATH"
[ -r "${XDG_CONFIG_HOME:-$HOME/.config}/bash/zsh-suggestd.bash" ] && . "${XDG_CONFIG_HOME:-$HOME/.config}/bash/zsh-suggestd.bash"
# END zsh-suggestd'
    ;;
  fish)
    mkdir -p "$FISH_CONF_DIR"
    cp "${SCRIPT_DIR}/contrib/zsh-suggestd.fish" "${FISH_CONF_DIR}/zsh-suggestd.fish"
    chmod 644 "${FISH_CONF_DIR}/zsh-suggestd.fish"
    printf 'Installed Fish integration -> %s/zsh-suggestd.fish\n' "$FISH_CONF_DIR"
    ;;
esac

SERVICE_ACTIVE=0
if [ "$INSTALL_SERVICE" -eq 1 ]; then
  if [ "$OS_NAME" = "Linux" ] && command -v systemctl >/dev/null 2>&1; then
    if systemctl --user show-environment >/dev/null 2>&1; then
      mkdir -p "$UNIT_DIR"
      "${BIN_DIR}/zsh-suggestd" init systemd > "${UNIT_DIR}/zsh-suggestd.service"
      chmod 644 "${UNIT_DIR}/zsh-suggestd.service"
      systemctl --user daemon-reload
      systemctl --user enable zsh-suggestd.service
      systemctl --user restart zsh-suggestd.service || true
      SERVICE_ACTIVE=1
      echo "Enabled systemd user service: zsh-suggestd.service"
    fi
  elif [ "$OS_NAME" = "Darwin" ] && command -v launchctl >/dev/null 2>&1; then
    mkdir -p "$LAUNCHD_DIR"
    "${BIN_DIR}/zsh-suggestd" init launchd > "$LAUNCHD_PLIST"
    chmod 644 "$LAUNCHD_PLIST"
    launchctl bootout "gui/${UID_NUM}" "$LAUNCHD_PLIST" >/dev/null 2>&1 || \
      launchctl unload "$LAUNCHD_PLIST" >/dev/null 2>&1 || true
    launchctl bootstrap "gui/${UID_NUM}" "$LAUNCHD_PLIST" >/dev/null 2>&1 || \
      launchctl load "$LAUNCHD_PLIST" >/dev/null 2>&1 || true
    SERVICE_ACTIVE=1
    printf 'Loaded macOS LaunchAgent -> %s\n' "$LAUNCHD_PLIST"
  fi
fi

if [ "$SERVICE_ACTIVE" -eq 0 ] && command -v pkill >/dev/null 2>&1; then
  pkill -u "$UID_NUM" -f '[z]sh-suggestd daemon' >/dev/null 2>&1 || true
fi

echo ""
printf 'Done! Open a new %s session and press Ctrl+Space to open the Command Builder TUI.\n' "$TARGET_SHELL"
