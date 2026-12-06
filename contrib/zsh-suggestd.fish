# Fish shell integration for zsh-suggestd Command Builder TUI

function _suggestd_fish_ensure_daemon
    type -q zsh-suggestd; or return
    set -l uid (id -u)
    set -l rt "$XDG_RUNTIME_DIR"
    if test -n "$rt"
        if test -S "$rt/zsh-suggestd.sock"
            return
        end
    end
    if test -S "/tmp/zsh-suggestd-$uid/daemon.sock"
        return
    end
    nohup zsh-suggestd daemon </dev/null >/dev/null 2>&1 &
    disown 2>/dev/null; or true
end

function _suggestd_fish_tui
    type -q zsh-suggestd; or return
    set -l buf (commandline -b)
    set -l out (zsh-suggestd tui --shell fish --cwd "$PWD" --initial "$buf" </dev/tty 2>/dev/null)
    set -l rc $status
    if test $rc -ne 0; or test -z "$out"
        commandline -f repaint
        return
    end

    set -l parts (string split -m 1 \t -- "$out")
    if test (count $parts) -ne 2
        commandline -f repaint
        return
    end

    set -l mode "$parts[1]"
    set -l cmd "$parts[2]"
    if test -z "$cmd"
        commandline -f repaint
        return
    end

    commandline -r -- "$cmd"
    if test "$mode" = "RUN"
        commandline -f execute
    else
        commandline -f end-of-line
        commandline -f repaint
    end
end

if status is-interactive
    _suggestd_fish_ensure_daemon
    if test "$ZSH_SUGGESTD_DISABLE_KEYBINDS" != "1"
        bind \c@ _suggestd_fish_tui 2>/dev/null; or true
        bind ctrl-space _suggestd_fish_tui 2>/dev/null; or true
    end
end
