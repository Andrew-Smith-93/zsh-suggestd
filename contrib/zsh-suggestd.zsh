# Preset-only Zsh autocomplete, command builder TUI, and inline flag cycling.
# Uses native zsh/net/socket to avoid per-keystroke subprocess forks.

zmodload zsh/net/socket 2>/dev/null || true

_suggestd_resolve_sock() {
  emulate -L zsh
  local rt="${XDG_RUNTIME_DIR:-}"
  if [[ -n "$rt" && -d "$rt" && ! -L "$rt" && -O "$rt" ]]; then
    if zmodload -F zsh/stat b:zstat 2>/dev/null; then
      local -A st
      if zstat -H st -- "$rt" 2>/dev/null && (( (st[mode] & 8#77) == 0 )); then
        REPLY="${rt%/}/zsh-suggestd.sock"
        return 0
      fi
    else
      REPLY="${rt%/}/zsh-suggestd.sock"
      return 0
    fi
  fi
  REPLY="/tmp/zsh-suggestd-${UID}/daemon.sock"
}

_suggestd_resolve_sock
typeset -g _SUGGESTD_SOCK="$REPLY"

_suggestd_sock_alive() {
  emulate -L zsh
  [[ -S "$_SUGGESTD_SOCK" && ! -L "$_SUGGESTD_SOCK" && -O "$_SUGGESTD_SOCK" ]] || return 1
  if whence -w zsocket >/dev/null 2>&1; then
    local fd=""
    if zsocket "$_SUGGESTD_SOCK" 2>/dev/null; then
      fd="$REPLY"
      exec {fd}>&-
      return 0
    fi
    return 1
  fi
  command zsh-suggestd status >/dev/null 2>&1
}

_suggestd_ensure_daemon() {
  emulate -L zsh
  (( $+commands[zsh-suggestd] )) || return 0
  _suggestd_sock_alive && return 0

  local sock_dir="${_SUGGESTD_SOCK:h}"
  if [[ ! -e "$sock_dir" ]]; then
    command mkdir -m 0700 "$sock_dir" 2>/dev/null || true
  fi
  [[ -d "$sock_dir" && ! -L "$sock_dir" && -O "$sock_dir" ]] || return 0

  local lock_dir="${sock_dir}/.autostart.lock"
  if [[ -d "$lock_dir" ]] && zmodload -F zsh/stat b:zstat 2>/dev/null && zmodload zsh/datetime 2>/dev/null; then
    local -A lst
    if zstat -H lst -- "$lock_dir" 2>/dev/null && (( EPOCHSECONDS - lst[mtime] > 5 )); then
      command rmdir "$lock_dir" 2>/dev/null || true
    fi
  fi

  if command mkdir -m 0700 "$lock_dir" 2>/dev/null; then
    (
      setopt NO_MONITOR NO_NOTIFY
      trap 'command rmdir "$lock_dir" 2>/dev/null || true' EXIT
      command nohup zsh-suggestd daemon </dev/null >/dev/null 2>&1 &!
      zmodload zsh/zselect 2>/dev/null || true
      local -i i=0
      while (( i < 10 )) && [[ ! -S "$_SUGGESTD_SOCK" ]]; do
        (( i++ ))
        if whence -w zselect >/dev/null 2>&1; then
          zselect -t 5 2>/dev/null || true
        else
          command sleep 0.05 2>/dev/null || break
        fi
      done
    ) >/dev/null 2>&1 &!
  fi
}

_suggestd_sync_env() {
  emulate -L zsh
  [[ -S "$_SUGGESTD_SOCK" && ! -L "$_SUGGESTD_SOCK" && -O "$_SUGGESTD_SOCK" ]] || return 0
  whence -w zsocket >/dev/null 2>&1 || return 0
  local safe_path="${PATH//[$'\t\r\n']/}"
  local safe_fpath="${FPATH//[$'\t\r\n']/}"
  local fd=""
  if zsocket "$_SUGGESTD_SOCK" 2>/dev/null; then
    fd="$REPLY"
    print -r -u "$fd" -- $'SYNC_ENV\t'"$safe_path"$'\t'"$safe_fpath" 2>/dev/null || true
    exec {fd}>&-
  fi
}

# Auto-start daemon on non-systemd setups (macOS, containers, minimal Linux)
if [[ -o interactive ]]; then
  _suggestd_ensure_daemon
  (
    setopt NO_MONITOR NO_NOTIFY
    _suggestd_sync_env
  ) >/dev/null 2>&1 &!
fi

typeset -gi _SUGGESTD_CYCLE_ACTIVE=0
typeset -g _SUGGESTD_CYCLE_BASE=""
typeset -g _SUGGESTD_CYCLE_PREFIX=""
typeset -g _SUGGESTD_CYCLE_SUFFIX=""
typeset -g _SUGGESTD_CYCLE_LAST_BUF=""
typeset -gi _SUGGESTD_CYCLE_IDX=0
typeset -ga _SUGGESTD_CYCLE_ITEMS=()

# Register suggestd strategy without dropping user's existing strategies unless requested
if [[ "${ZSH_SUGGESTD_OVERRIDE_STRATEGY:-0}" == "1" ]]; then
  typeset -ga ZSH_AUTOSUGGEST_STRATEGY=(suggestd)
elif (( ! ${+ZSH_AUTOSUGGEST_STRATEGY} )); then
  typeset -ga ZSH_AUTOSUGGEST_STRATEGY=(suggestd)
elif (( ! ${ZSH_AUTOSUGGEST_STRATEGY[(Ie)suggestd]} )); then
  ZSH_AUTOSUGGEST_STRATEGY=(suggestd "${ZSH_AUTOSUGGEST_STRATEGY[@]}")
fi
typeset -ga ZSH_AUTOSUGGEST_CLEAR_WIDGETS
ZSH_AUTOSUGGEST_CLEAR_WIDGETS+=(
  suggestd-cycle-next
  suggestd-cycle-prev
  suggestd-cycle-undo
  suggestd-fzf-pick
)

_zsh_autosuggest_strategy_suggestd() {
  emulate -L zsh
  typeset -g suggestion=""

  local buf="${1:-}"
  [[ -n "$buf" ]] || return 0
  # Reject control whitespace to preserve single-line TSV framing
  [[ "$buf" == *$'\t'* || "$buf" == *$'\n'* || "$buf" == *$'\r'* ]] && return 0

  local fd="" line=""
  if [[ -S "$_SUGGESTD_SOCK" && ! -L "$_SUGGESTD_SOCK" && -O "$_SUGGESTD_SOCK" ]] && whence -w zsocket >/dev/null 2>&1; then
    if zsocket "$_SUGGESTD_SOCK" 2>/dev/null; then
      fd="$REPLY"
      print -r -u "$fd" -- $'SUGGEST\t'"${PWD//$'\t'/ }"$'\t'"$buf" 2>/dev/null || true
      IFS='' read -r -u "$fd" -t 0.4 line 2>/dev/null || true
      exec {fd}>&-
    fi
  elif [[ "${ZSH_SUGGESTD_CLI_FALLBACK:-0}" == "1" ]] && (( $+commands[zsh-suggestd] )); then
    line=$(command zsh-suggestd suggest --cwd "$PWD" "$buf" 2>/dev/null | head -n 1) || true
  fi

  local sug="${line%%$'\t'*}"
  if [[ -n "$sug" && "$sug" != *[[:cntrl:]]* && "$sug" == "$buf"* && "$sug" != "$buf" ]]; then
    typeset -g suggestion="$sug"
  fi
}

_suggestd_query_list() {
  emulate -L zsh
  local buf="${1:-}"
  _SUGGESTD_CYCLE_ITEMS=()
  [[ "$buf" == *$'\t'* || "$buf" == *$'\n'* || "$buf" == *$'\r'* ]] && return 1

  local fd="" line=""
  if [[ -S "$_SUGGESTD_SOCK" && ! -L "$_SUGGESTD_SOCK" && -O "$_SUGGESTD_SOCK" ]] && whence -w zsocket >/dev/null 2>&1 && zsocket "$_SUGGESTD_SOCK" 2>/dev/null; then
    fd="$REPLY"
    print -r -u "$fd" -- $'LIST\t'"${PWD//$'\t'/ }"$'\t'"$buf" 2>/dev/null || true
    while IFS='' read -r -u "$fd" -t 0.8 line 2>/dev/null; do
      [[ -n "$line" ]] && _SUGGESTD_CYCLE_ITEMS+=("$line")
    done
    exec {fd}>&-
    return 0
  fi

  if (( $+commands[zsh-suggestd] )); then
    local raw_list="" ln=""
    raw_list=$(command zsh-suggestd list --cwd "$PWD" "$buf" 2>/dev/null) || true
    if [[ -n "$raw_list" ]]; then
      for ln in "${(@f)raw_list}"; do
        [[ -n "$ln" ]] && _SUGGESTD_CYCLE_ITEMS+=("$ln")
      done
    fi
    return 0
  fi
  return 1
}

_suggestd_compute_prefix() {
  emulate -L zsh
  local lbuf="${1:-}"
  if [[ -z "$lbuf" || "$lbuf" == *[[:space:]\|\;\&] ]]; then
    REPLY="$lbuf"
  else
    local cur_tok="${lbuf##*[[:space:]\|\;\&]}"
    REPLY="${lbuf%"$cur_tok"}"
  fi
}

_suggestd_cycle() {
  emulate -L zsh
  local -i delta="$1"

  if (( ! _SUGGESTD_CYCLE_ACTIVE )) || [[ "$BUFFER" != "$_SUGGESTD_CYCLE_LAST_BUF" ]]; then
    _SUGGESTD_CYCLE_BASE="$BUFFER"
    _SUGGESTD_CYCLE_SUFFIX="$RBUFFER"
    _suggestd_compute_prefix "$LBUFFER"
    _SUGGESTD_CYCLE_PREFIX="$REPLY"

    _suggestd_query_list "$LBUFFER" || true
    local -i total=${#_SUGGESTD_CYCLE_ITEMS}
    if (( total == 0 )); then
      _SUGGESTD_CYCLE_ACTIVE=0
      zle -M "No preset flags or subcommands found for this command"
      return 0
    fi

    _SUGGESTD_CYCLE_ACTIVE=1
    if (( delta >= 0 )); then
      _SUGGESTD_CYCLE_IDX=1
    else
      _SUGGESTD_CYCLE_IDX=$total
    fi
  else
    local -i total=${#_SUGGESTD_CYCLE_ITEMS}
    if (( total == 0 )); then
      _SUGGESTD_CYCLE_ACTIVE=0
      return 0
    fi
    (( _SUGGESTD_CYCLE_IDX = ((_SUGGESTD_CYCLE_IDX - 1 + delta) % total + total) % total + 1 ))
  fi

  local -i total=${#_SUGGESTD_CYCLE_ITEMS}
  local raw="${_SUGGESTD_CYCLE_ITEMS[$_SUGGESTD_CYCLE_IDX]}"
  local -a fields=("${(@ps:\t:)raw}")
  local ins="${fields[1]:-}"
  local lbl="${fields[2]:-}"
  local kind="${fields[3]:-}"
  local desc="${fields[4]:-}"

  POSTDISPLAY=""
  BUFFER="${_SUGGESTD_CYCLE_PREFIX}${ins}${_SUGGESTD_CYCLE_SUFFIX}"
  CURSOR=$(( ${#_SUGGESTD_CYCLE_PREFIX} + ${#ins} ))
  _SUGGESTD_CYCLE_LAST_BUF="$BUFFER"

  local header="[${_SUGGESTD_CYCLE_IDX}/${total}] ${lbl} (${kind})"
  if [[ -n "$desc" ]]; then
    header+="  -  ${desc}"
  fi
  zle -M "${header}"$'\n'"  Alt+↓/↑ or Alt+J/K cycle · Ctrl+Space visual builder · Alt+O undo · Space keep"
}

suggestd-cycle-next() {
  emulate -L zsh
  _suggestd_cycle 1
}

suggestd-cycle-prev() {
  emulate -L zsh
  _suggestd_cycle -1
}

suggestd-cycle-undo() {
  emulate -L zsh
  if (( _SUGGESTD_CYCLE_ACTIVE )) && [[ "$BUFFER" == "$_SUGGESTD_CYCLE_LAST_BUF" ]]; then
    POSTDISPLAY=""
    BUFFER="$_SUGGESTD_CYCLE_BASE"
    CURSOR=${#_SUGGESTD_CYCLE_BASE}
    _SUGGESTD_CYCLE_ACTIVE=0
    zle -M ""
  fi
}

suggestd-fzf-pick() {
  emulate -L zsh
  if (( ! $+commands[zsh-suggestd] )); then
    zle -M "zsh-suggestd binary not found in PATH"
    return 0
  fi

  _SUGGESTD_CYCLE_ACTIVE=0
  local lbuf="$LBUFFER" rbuf="$RBUFFER"
  local out="" rc=1 mode="" cmd=""

  out=$(command zsh-suggestd tui --shell zsh --cwd "$PWD" --initial "$lbuf" </dev/tty 2>/dev/null)
  rc=$?

  if (( rc == 0 )) && [[ -n "$out" && "$out" == *$'\t'* ]]; then
    mode="${out%%$'\t'*}"
    cmd="${out#*$'\t'}"
    POSTDISPLAY=""
    if [[ -z "$cmd" || "$cmd" == *[[:cntrl:]]* ]]; then
      zle -M "zsh-suggestd: refused unsafe control characters in command"
      zle reset-prompt
      return 0
    fi
    if [[ "$mode" == "RUN" ]]; then
      if [[ -n "${rbuf//[[:space:]]/}" ]]; then
        BUFFER="${cmd} ${rbuf}"
        CURSOR=$(( ${#cmd} + 1 ))
        zle -M "zsh-suggestd: trailing prompt text kept for review; press Enter to run"
      else
        BUFFER="$cmd"
        CURSOR=${#cmd}
        zle accept-line
        return 0
      fi
    elif [[ "$mode" == "EDIT" ]]; then
      BUFFER="${cmd} ${rbuf}"
      CURSOR=$(( ${#cmd} + 1 ))
    fi
  fi
  zle reset-prompt
}

_suggestd_reset_cycle() {
  emulate -L zsh
  _SUGGESTD_CYCLE_ACTIVE=0
}

zle -N suggestd-cycle-next
zle -N suggestd-cycle-prev
zle -N suggestd-cycle-undo
zle -N suggestd-fzf-pick

_suggestd_apply_keybinds() {
  emulate -L zsh
  [[ "${ZSH_SUGGESTD_DISABLE_KEYBINDS:-0}" == "1" ]] && return 0
  local tui_key="${ZSH_SUGGESTD_TUI_KEY:-^@}"
  local next_key="${ZSH_SUGGESTD_NEXT_KEY:-^[j}"
  local prev_key="${ZSH_SUGGESTD_PREV_KEY:-^[k}"
  local undo_key="${ZSH_SUGGESTD_UNDO_KEY:-^[o}"
  local km=""
  for km in emacs viins; do
    bindkey -M "$km" '^[[1;3B' suggestd-cycle-next 2>/dev/null || true
    bindkey -M "$km" '^[^[[B'  suggestd-cycle-next 2>/dev/null || true
    bindkey -M "$km" '^[[1;3A' suggestd-cycle-prev 2>/dev/null || true
    bindkey -M "$km" '^[^[[A'  suggestd-cycle-prev 2>/dev/null || true
    bindkey -M "$km" "$next_key" suggestd-cycle-next 2>/dev/null || true
    bindkey -M "$km" "$prev_key" suggestd-cycle-prev 2>/dev/null || true
    bindkey -M "$km" "$undo_key" suggestd-cycle-undo 2>/dev/null || true
    bindkey -M "$km" "$tui_key"  suggestd-fzf-pick   2>/dev/null || true
  done
  bindkey -M vicmd "$tui_key" suggestd-fzf-pick 2>/dev/null || true
}

_suggestd_apply_keybinds
if [[ "${ZSH_SUGGESTD_DISABLE_KEYBINDS:-0}" != "1" ]]; then
  typeset -ga zvm_after_init_commands
  zvm_after_init_commands+=(_suggestd_apply_keybinds)
fi

autoload -Uz add-zsh-hook
add-zsh-hook precmd _suggestd_reset_cycle
