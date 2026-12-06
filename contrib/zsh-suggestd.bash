# Bash integration for zsh-suggestd Command Builder TUI

_suggestd_bash_sock_alive() {
  command -v zsh-suggestd >/dev/null 2>&1 || return 1
  local rt="${XDG_RUNTIME_DIR:-}"
  if [[ -n "$rt" && -S "${rt%/}/zsh-suggestd.sock" ]]; then
    return 0
  fi
  local uid
  uid="${UID:-$(id -u)}"
  [[ -S "/tmp/zsh-suggestd-${uid}/daemon.sock" ]]
}

_suggestd_bash_ensure_daemon() {
  command -v zsh-suggestd >/dev/null 2>&1 || return 0
  if ! _suggestd_bash_sock_alive; then
    nohup zsh-suggestd daemon </dev/null >/dev/null 2>&1 &
  fi
}

_suggestd_bash_tui() {
  command -v zsh-suggestd >/dev/null 2>&1 || return 0
  local before="${READLINE_LINE:0:$READLINE_POINT}"
  local after="${READLINE_LINE:$READLINE_POINT}"
  local out rc mode cmd
  out="$(zsh-suggestd tui --shell bash --cwd "$PWD" --initial "$before" </dev/tty 2>/dev/null)"
  rc=$?
  [[ $rc -eq 0 && -n "$out" && "$out" == *$'\t'* ]] || return 0

  mode="${out%%$'\t'*}"
  cmd="${out#*$'\t'}"
  if [[ -z "$cmd" || "$cmd" == *$'\n'* || "$cmd" == *$'\r'* ]]; then
    return 0
  fi

  if [[ "$mode" == "RUN" && -z "${after//[[:space:]]/}" ]]; then
    READLINE_LINE="$cmd"
    READLINE_POINT=${#READLINE_LINE}
    eval "$cmd"
    READLINE_LINE=""
    READLINE_POINT=0
  else
    READLINE_LINE="${cmd}${after:+ $after}"
    READLINE_POINT=${#cmd}
  fi
}

if [[ $- == *i* ]]; then
  _suggestd_bash_ensure_daemon
  if [[ "${ZSH_SUGGESTD_DISABLE_KEYBINDS:-0}" != "1" ]]; then
    bind -x '"\C-@":_suggestd_bash_tui' 2>/dev/null || true
    bind -x '"\C- ":_suggestd_bash_tui' 2>/dev/null || true
  fi
fi
