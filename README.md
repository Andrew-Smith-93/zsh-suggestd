# zsh-suggestd

Zero-dependency Rust daemon, interactive visual Command Builder TUI, and preset-only Zsh autocomplete (`zsh-autosuggestions` strategy)—designed so anyone can discover, understand, and build terminal commands without memorizing flags or polluting history (while keeping `~/.zsh_history` 100% intact for `Ctrl+R` and history navigation).

Works across **Linux** (Debian/Ubuntu, Arch, Fedora, openSUSE, Alpine) and **macOS** (Apple Silicon & Intel).

## Features

- **Custom Visual Command Builder TUI (`Ctrl+Space`):**
  - **One Flicker-Free Screen:** Built natively in pure Rust (`/dev/tty` raw mode, SGR mouse click/scroll support, synchronized frames) with a **pinned Command Bar** showing colorized token pills, plain-English live explanation, `[ ↶ Undo ]`, `[ ✕ Clear ]`, and yellow `⚠` safety cautions for destructive/admin commands (`rm`, `dd`, `shred`, `mkfs*`, `wipefs`, `sudo`).
  - **Short & Simple Descriptions:** Concise 2–5 word plain-English descriptions with clean **6-tab** navigation (`★ Popular`, `✦ Guided`, `✦ Ask AI`, `Files`, `System`, `All`) and progressive **Top-6** disclosure + clickable **`▾ Show all`** toggles.
  - **Typo-Tolerant Goal Search & 20 Guided Walkthroughs:** Type what you want to do in plain English—even with typos (e.g., `"fnd big fil"`, `"unzp"`, `"kil port"`)—and answer simple step-by-step questions with live command preview, local file picking, SSH hosts, and service units. Package/service/log walkthroughs automatically adapt to your OS/distro (`apt`, `pacman`, `dnf`, `brew`, `zypper`, `apk`, `systemctl`/`rc-service`/`launchctl`, `lsof`/`ss`, `journalctl`/`log`).
  - **Optional Multi-Provider AI (`Ctrl+A` / `✦ Ask AI`):** Type a natural-language prompt and get a single command, plain-English summary, and per-flag explanation (`How this works:`), plus `[ Customize in Builder ]`, `[ ▶ Run Now ]`, and `[ ✎ Put on Prompt ]`. Everything else works 100% offline with zero AI required.
- **Preset-only inline autofill (`ZSH_AUTOSUGGEST_STRATEGY=(suggestd)`):** Ghost-text suggestions come strictly from installed binaries, Zsh builtins, Zsh/Fish/Bash completions, bounded safe `--help`/`-h` parsing, `man` pages, and dynamic targets (SSH config, systemd units, `Makefile`/`package.json` scripts)—never typos from history. (TUI `Ctrl+Space` and inline flag cycling `Alt+J`/`Alt+K` also work standalone without `zsh-autosuggestions` or Oh My Zsh.)
- **Zero external crate dependencies:** Compiles offline with Rust `std`.
- **Sub-millisecond Zsh IPC:** Uses Zsh's native `zsh/net/socket` (`zsocket`) over Unix sockets (`$XDG_RUNTIME_DIR/zsh-suggestd.sock` when verified `0700` user-owned, else `/tmp/zsh-suggestd-$UID/daemon.sock`) with zero per-keystroke process forks.

## Quick Install

Requirements: `zsh`, Rust (`cargo`), and `git` (`curl` only needed if you use HTTPS AI APIs).

```sh
git clone https://github.com/Andrew-Smith-93/zsh-suggestd.git
cd zsh-suggestd
./install.sh
```

Then open a new terminal (or run `source "${XDG_CONFIG_HOME:-$HOME/.config}/zsh/zsh-suggestd.zsh"`) and press **`Ctrl+Space`**.

<details>
<summary>Manual Install (Linux &amp; macOS)</summary>

```sh
cargo test
cargo build --release
mkdir -p ~/.local/bin "${XDG_CONFIG_HOME:-$HOME/.config}/zsh"
install -m 755 target/release/zsh-suggestd ~/.local/bin/zsh-suggestd
install -m 644 contrib/zsh-suggestd.zsh "${XDG_CONFIG_HOME:-$HOME/.config}/zsh/zsh-suggestd.zsh"

# Linux with systemd user session (optional — plugin also auto-starts the daemon if needed):
mkdir -p "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
install -m 644 contrib/zsh-suggestd.service "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/zsh-suggestd.service"
systemctl --user daemon-reload
systemctl --user enable --now zsh-suggestd.service
```

Add at the bottom of `${ZDOTDIR:-$HOME}/.zshrc` (below Powerlevel10k instant prompt and `zsh-autosuggestions` if installed):

```zsh
# BEGIN zsh-suggestd
export PATH="$HOME/.local/bin:$PATH"
[[ -r "${XDG_CONFIG_HOME:-$HOME/.config}/zsh/zsh-suggestd.zsh" ]] && source "${XDG_CONFIG_HOME:-$HOME/.config}/zsh/zsh-suggestd.zsh"
# END zsh-suggestd
```

</details>

## AI Providers (`Ctrl+A` / `✦ Ask AI`)

`Ask AI` auto-detects whichever backend you already have configured—zero setup needed for local Ollama:

| Backend | How to Enable | Default Model |
|---|---|---|
| **Ollama (local, free)** | Have `ollama serve` running with any pulled model (`ollama pull qwen3:8b`, `llama3.2`, etc.) | Auto-selects best installed model |
| **Google Gemini** | `export GEMINI_API_KEY=...` (or `GOOGLE_API_KEY`) | `gemini-2.5-flash` |
| **OpenAI** | `export OPENAI_API_KEY=...` | `gpt-4o-mini` |
| **Anthropic Claude** | `export ANTHROPIC_API_KEY=...` | `claude-haiku-4-5` |
| **Groq** | `export GROQ_API_KEY=...` | `llama-3.3-70b-versatile` |
| **OpenRouter** | `export OPENROUTER_API_KEY=...` | `openai/gpt-4o-mini` |
| **LM Studio / Custom** | `export ZSH_SUGGESTD_AI_URL=http://127.0.0.1:1234/v1/chat/completions` (HTTPS required for remote URLs) | `default` (or override) |

Override defaults anytime via env vars or `~/.config/zsh-suggestd/config` (`KEY=VALUE`):
- `ZSH_SUGGESTD_AI_PROVIDER` / `AI_PROVIDER` (`ollama`, `gemini`, `openai`, `anthropic`, `groq`, `openrouter`, `custom`)
- `ZSH_SUGGESTD_AI_MODEL` / `AI_MODEL` (e.g. `llama3.2`, `gpt-4o`, `gemini-2.5-pro`)
- `ZSH_SUGGESTD_AI_URL` / `AI_URL` (must be `https://` for remote endpoints; `http://` is restricted to loopback)
- `ZSH_SUGGESTD_AI_KEY` / `AI_API_KEY` (optional Bearer key for custom OpenAI-compatible endpoints)
- `OLLAMA_HOST` (e.g. `127.0.0.1:11434`)

If you store API keys in `~/.config/zsh-suggestd/config`, restrict file permissions so other local users cannot read them:

```sh
mkdir -p ~/.config/zsh-suggestd && chmod 700 ~/.config/zsh-suggestd
touch ~/.config/zsh-suggestd/config && chmod 600 ~/.config/zsh-suggestd/config
```

## Privacy & Security

- **100% offline by default:** All command indexing, completion parsing, `--help` / `man` inspection, guided walkthroughs, plain-English explanations, safety checks, and inline suggestions run locally with zero network requests and zero telemetry. `~/.zsh_history` is never modified or uploaded.
- **What `Ask AI` sends (and when):** Network requests occur **only** when you explicitly submit a prompt in `Ask AI` (`Ctrl+A`). Only your natural-language prompt, your OS name (`Linux` or `macOS`), and your current working directory path (`cwd`) are sent to the configured local Ollama server or HTTPS AI provider. Shell history, environment variables, and file contents are never sent.
- **Credential & transport hygiene:** Remote AI requests require HTTPS (`curl --proto =https --proto-redir =https`), and API keys are passed through a temporary `0600` `curl -K` config file inside a `0700` user-owned runtime directory so credentials never appear in process arguments (`ps`).
- **Execution guardrails:** Commands flagged as destructive or elevated show a yellow `⚠` caution banner; AI-generated or high-risk commands require a second explicit confirmation before `Run Now` executes them, and `Ctrl+E` (`Put on Prompt`) always lets you inspect and edit commands on your Zsh prompt before pressing Enter.
- **Local trust boundaries:** Daemon sockets and `~/.cache/zsh-suggestd` caches live in `0700` user-owned directories with `0600` file permissions, and automatic `--help` probing is restricted to root/user-owned non-writable system directories. See [SECURITY.md](SECURITY.md) for details.

## Keybindings

| Shortcut | Action |
|---|---|
| `Ctrl + Space` | Open **Visual Command Builder TUI** (mouse + keyboard) |
| `Ctrl + A` | Inside TUI: Jump straight to **Ask AI** (`✦ Ask AI`) |
| `Tab` / `Shift + Tab` | Switch category tabs in picker; toggle checkboxes in Options |
| `Ctrl + R` / `Ctrl + E` | Inside TUI: **`Run Now`** / **`Put on Prompt`** (`Esc` cancels) |
| `Alt + ↓` / `Alt + J` | Cycle **next** preset flag/subcommand inline on the prompt |
| `Alt + ↑` / `Alt + K` | Cycle **previous** preset flag/subcommand inline |
| `Alt + O` | Undo inline cycle step |

## CLI Subcommands

- `zsh-suggestd daemon` — run the Unix-socket suggestion & lookup daemon
- `zsh-suggestd tui [--cwd <dir>] [--initial <buf>]` — launch the interactive visual Command Builder TUI
- `zsh-suggestd status` — print daemon stats (`commands`, `specs_cached`, `uptime_s`, `socket`)
- `zsh-suggestd reload` — rebuild command & `apropos` index and clear spec caches
- `zsh-suggestd suggest [--cwd <dir>] <buffer>` — query passive preset inline suggestion
- `zsh-suggestd list [--cwd <dir>] <buffer>` — list all preset subcommands/targets/flags for buffer
- `zsh-suggestd explain <buffer>` — print plain-English explanation of a command / pipeline / chain
- `zsh-suggestd safety <buffer>` — print safety caution message if buffer contains destructive/elevated commands

## Uninstall

Using the installer script (stops the daemon/service, removes installed files, and cleans `${ZDOTDIR:-$HOME}/.zshrc`):

```sh
./install.sh --uninstall
```

<details>
<summary>Manual Uninstall</summary>

```sh
# Linux (systemd user session)
systemctl --user disable --now zsh-suggestd.service 2>/dev/null || true
rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/zsh-suggestd.service"
systemctl --user daemon-reload 2>/dev/null || true

# Stop any standalone daemon (macOS / non-systemd)
pkill -u "$(id -u)" -f '[z]sh-suggestd daemon' 2>/dev/null || true

# Remove installed binary, Zsh plugin, and runtime socket
rm -f ~/.local/bin/zsh-suggestd \
      "${XDG_CONFIG_HOME:-$HOME/.config}/zsh/zsh-suggestd.zsh" \
      "/tmp/zsh-suggestd-$(id -u)/daemon.sock"
rmdir "/tmp/zsh-suggestd-$(id -u)" 2>/dev/null || true
```

Then remove the `# BEGIN zsh-suggestd` ... `# END zsh-suggestd` block from `${ZDOTDIR:-$HOME}/.zshrc`, and optionally remove cached specs or AI config:

```sh
rm -rf ~/.cache/zsh-suggestd ~/.config/zsh-suggestd
```

</details>

## License

[MIT](LICENSE)
