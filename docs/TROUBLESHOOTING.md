# Troubleshooting

---

## `Ctrl+Space` Does Nothing or Switches Input Language

- **macOS Input Source shortcut:** macOS binds `Ctrl+Space` to "Select the previous input source" by default. Disable or remap it in *System Settings -> Keyboard -> Keyboard Shortcuts -> Input Sources*, or bind another key before initializing `zsh-suggestd`:
  ```zsh
  export ZSH_SUGGESTD_TUI_KEY='^G'
  eval "$(zsh-suggestd init zsh)"
  ```
- **tmux / terminal multiplexer:** If `Ctrl+Space` is intercepted by tmux or another plugin, inspect `bindkey '^@'` in Zsh (`bindkey -M viins '^@'` if using Vi mode), or override `ZSH_SUGGESTD_TUI_KEY`.
- **Disable automatic bindings altogether:** Set `ZSH_SUGGESTD_DISABLE_KEYBINDS=1` and bind `suggestd-fzf-pick` manually.

---

## Daemon Is Not Running or Feels Stale

Check status directly:

```sh
zsh-suggestd status
```

Expected output:

```text
ok	commands=3231	specs_cached=53	uptime_s=42	socket=/run/user/1000/zsh-suggestd.sock
```

If it prints `zsh-suggestd daemon is not running`:

- **Linux (`systemd --user`):**
  ```sh
  systemctl --user status zsh-suggestd.service
  systemctl --user restart zsh-suggestd.service
  ```
- **macOS (`launchd`) or standalone:**
  Verify permissions on `$XDG_RUNTIME_DIR` or `/tmp/zsh-suggestd-$(id -u)`. Both client and server refuse sockets inside symlinked directories or directories not owned by your UID with mode `0700`.

After installing a new CLI binary or completion script, refresh the index without restarting the daemon:

```sh
zsh-suggestd reload
```

---

## Inline Ghost Text Does Not Appear in Zsh

1. Confirm `zsh-autosuggestions` is installed and sourced **before** `eval "$(zsh-suggestd init zsh)"` in `~/.zshrc`.
2. Check your active strategy array:
   ```zsh
   echo "$ZSH_AUTOSUGGEST_STRATEGY"
   ```
   It should include `suggestd`. Note that another plugin sourced *later* may overwrite `ZSH_AUTOSUGGEST_STRATEGY`.
3. `zsh-suggestd` follows the prefix rule intentionally: it suggests only when completing a partial word (or an enum value after a known value-taking flag such as `curl -X `). Pressing `Alt+J` (`Alt+Down`) shows all preset flags and subcommands even on a trailing space.

---

## Newly Installed Tool Has Missing Flags

1. Run `zsh-suggestd reload` so `zsh-suggestd` rescans `$PATH` and `$FPATH`.
2. If your completions live outside standard directories, export them in `ZSH_SUGGESTD_FPATH`.
3. For security, automatic `--help` probing skips user-writable directories like `~/.local/bin` by default. If you installed trusted binaries in a non-system prefix with safe permissions (`0755`, owned by you or root), opt that directory in:
   ```sh
   export ZSH_SUGGESTD_TRUSTED_PROBE_DIRS="$HOME/.local/bin"
   ```
   (or set `TRUSTED_PROBE_DIRS=...` in `~/.config/zsh-suggestd/config`).

---

## Slow Startup on WSL

`zsh-suggestd` detects WSL (`WSL_DISTRO_NAME` or `/proc/sys/fs/binfmt_misc/WSLInterop`) and skips indexing Windows `/mnt/<drive>` directories in `$PATH` by default so shell/daemon startup stays fast. To include Windows executables anyway:

```sh
export ZSH_SUGGESTD_INDEX_WSL_WINDOWS=1
```

---

## Selecting Text With the Mouse or Glitchy Box Characters

- **Copy/select text in terminal:** The TUI enables mouse tracking (`?1000h` / `?1006h`) on capable terminals. Hold **Shift** (or **Option/Fn** depending on your terminal emulator) while dragging with your mouse to select text normally.
- **Garbled Unicode/box borders or legacy terminals:** Run `zsh-suggestd tui --ascii` (or set `ZSH_SUGGESTD_ASCII=1`).
- **Disable colors:** Export `NO_COLOR=1` or run `zsh-suggestd tui --no-color`.

---

## `Ask AI` Errors or Timeouts

- **"No AI backend found":** Ensure `ollama serve` is running locally with a pulled model (`ollama list`), or export an API key (such as `GEMINI_API_KEY` or `OPENAI_API_KEY`) or add it to `chmod 600 ~/.config/zsh-suggestd/config`. See [Configuration](CONFIGURATION.md).
- **Local Ollama first-query timeout:** First query cold-loading a 7B/8B model waits up to `60s`. Press `Enter` to retry once the model finishes loading into memory, or run a small fast model (`llama3.2:3b`, `qwen3:8b`).
- **"Refusing plaintext HTTP to non-loopback AI host":** Remote endpoints (`AI_URL`, `OPENAI_BASE_URL`, remote `OLLAMA_HOST`) must use `https://`. Plaintext `http://` is permitted only for `127.0.0.1`, `localhost`, and `[::1]`.
- **"Failed to run curl":** Install `curl` to use cloud/HTTPS AI endpoints. Local loopback Ollama (`127.0.0.1:11434`) works with pure Rust TCP and does not require `curl`.
