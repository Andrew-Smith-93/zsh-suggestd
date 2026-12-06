# zsh-suggestd

[![Crates.io](https://img.shields.io/crates/v/zsh-suggestd.svg)](https://crates.io/crates/zsh-suggestd)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](https://github.com/Andrew-Smith-93/zsh-suggestd/blob/main/LICENSE)
[![Zero Dependencies](https://img.shields.io/badge/dependencies-0%20crates-brightgreen.svg)](#features)
[![Platforms](https://img.shields.io/badge/platform-Linux%20%7C%20macOS-informational.svg)](#quick-start)

Zero-dependency Rust **visual terminal Command Builder TUI** + **background preset-only autocomplete daemon** for **Zsh, Bash, and Fish**—built so anyone can discover, understand, and assemble terminal commands visually without memorizing flags, polluting shell history, or pulling external crates.

Works across **Linux** (Debian/Ubuntu, Arch, Fedora, openSUSE, Alpine, Void, Gentoo, NixOS, WSL2), **macOS** (Apple Silicon & Intel, Homebrew/MacPorts, LaunchAgent), and **BSD** (FreeBSD, OpenBSD, NetBSD).

---

## What's Inside (Both the Visual TUI & Background Daemon in One Binary)

Installing `zsh-suggestd` gives you **two tightly integrated terminal tools** inside one single zero-dependency binary:

| Component | How You Use It | What It Does |
|---|---|---|
| **Visual Command Builder TUI** | Press **`Ctrl+Space`** in Zsh/Bash/Fish (or run `zsh-suggestd tui`) | Opens a full-screen interactive terminal UI (mouse + keyboard, light/dark theme safe, `NO_COLOR`, `--ascii`, narrow panes) with plain-English command descriptions, typo-tolerant **Guided Walkthroughs**, visual flag checkboxes, pipe/chain builders, yellow `⚠` safety cautions, and optional **Ask AI** (`Ctrl+A`). |
| **Background Preset Daemon** | Auto-started on shell startup (`zsh-suggestd daemon` / `systemd` / `launchd`) | Indexes installed binaries, Zsh/Fish/Bash completions, bounded `--help`, `man` pages, SSH `config`/`Include`/`known_hosts`, systemd/OpenRC/launchd units, Git refs/remotes, Compose services, kubeconfig, and `Makefile`/`justfile`/`Taskfile`/`Cargo.toml`/`package.json`/`deno.json`/`pyproject.toml` targets. |

> You never have to leave your terminal, `~/.zsh_history` is never modified or queried for suggestions, and everything except optional `Ask AI` runs **100% offline**.

---

## Quick Start

Requirements: `zsh` and Rust (`cargo`) (`curl` only needed if you use HTTPS AI APIs).

### Option 1 — Install via Cargo (`crates.io`, 2 commands)

```sh
cargo install zsh-suggestd

# Zsh (~/.zshrc):
echo 'eval "$(zsh-suggestd init zsh)"' >> "${ZDOTDIR:-$HOME}/.zshrc"

# Bash (~/.bashrc):
echo 'eval "$(zsh-suggestd init bash)"' >> ~/.bashrc

# Fish (~/.config/fish/config.fish):
echo 'zsh-suggestd init fish | source' >> "${XDG_CONFIG_HOME:-$HOME/.config}/fish/config.fish"
```

Open a new shell and press **`Ctrl+Space`**. On macOS and non-systemd systems, `init` automatically manages the background daemon on interactive shell startup.

Zsh plugin managers (Oh My Zsh, Zinit, Zim, Antigen, Sheldon) can also load `Andrew-Smith-93/zsh-suggestd` directly via `zsh-suggestd.plugin.zsh` (and `zsh-vi-mode` keybinds are preserved automatically via `zvm_after_init_commands`).

<details>
<summary>Optional: enable systemd (Linux) or launchd (macOS) background service</summary>

```sh
# Linux (systemd --user)
mkdir -p "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
zsh-suggestd init systemd > "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/zsh-suggestd.service"
systemctl --user daemon-reload
systemctl --user enable --now zsh-suggestd.service

# macOS (LaunchAgent)
mkdir -p ~/Library/LaunchAgents
zsh-suggestd init launchd > ~/Library/LaunchAgents/com.zsh-suggestd.daemon.plist
launchctl load ~/Library/LaunchAgents/com.zsh-suggestd.daemon.plist
```

</details>

### Option 2 — Build & Install from Source (POSIX `./install.sh`)

```sh
git clone https://github.com/Andrew-Smith-93/zsh-suggestd.git
cd zsh-suggestd
./install.sh                  # auto-detects Zsh, Bash, or Fish
# Or pick shell explicitly: ./install.sh --shell bash   (or --shell fish)
```

Then open a new terminal (or run `source "${XDG_CONFIG_HOME:-$HOME/.config}/zsh/zsh-suggestd.zsh"`) and press **`Ctrl+Space`**.

<details>
<summary>Manual Source Install (Linux &amp; macOS)</summary>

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

---

## Walkthrough: Using `zsh-suggestd` Step by Step

### 1. Press `Ctrl+Space` to Open the Visual Command Builder

From any Zsh prompt, press **`Ctrl+Space`**. You get a flicker-free native terminal UI with a **pinned Command Bar** at the top, **6 clean tabs** (`★ Popular`, `✦ Guided`, `✦ Ask AI`, `Files`, `System`, `All`), plain-English descriptions (2–5 words), and progressive **Top-6** results (click `▾ Show all` anytime). Click with your mouse or navigate with `↑` / `↓` and `Tab`.

![zsh-suggestd Home Screen](https://raw.githubusercontent.com/Andrew-Smith-93/zsh-suggestd/main/docs/screenshots/01-home.png)

### 2. Type What You Want in Plain English (Typos OK!) → Guided Walkthroughs

Don't remember whether the command is `find`, `fd`, `rg`, `tar`, or `ss`? Just type your goal—even with typos like `fnd big fil`, `unzp`, or `kil port`.

`zsh-suggestd` fuzzy-matches your goal to **20 interactive Guided Walkthroughs** and walks you step-by-step with live command previews, local file pickers, SSH hosts from `~/.ssh/config`, and live systemd/launchctl units—automatically adapting commands to your OS package manager (`apt`, `pacman`, `dnf`, `brew`, `zypper`, `apk`).

![zsh-suggestd Typo Search and Guided Walkthrough](https://raw.githubusercontent.com/Andrew-Smith-93/zsh-suggestd/main/docs/screenshots/02-guided-walkthrough.png)

### 3. Pick Commands, Flags, Targets & Pipes Visually

Select any command (for example `ls`, `git`, `tar`, or `curl`) to enter the **Builder Hub**:
- **Add Options:** Check off as many flags as you want with `Tab` or mouse clicks (`[✓]`), filter flags by keyword (`"hidden"`, `"size"`), and see plain-English explanations on the right.
- **Add File or Text / Dynamic Targets:** Pick local files/folders, `Makefile` targets, `package.json` scripts, SSH hosts, or service units without typing paths by hand.
- **Chain or Save (`|` / `&&` / `>`):** String together pipelines (`grep`, `jq`, `sort`, `less`) or output redirections cleanly.

When ready, choose **`[ ▶ Run Now Ctrl+R ]`** to execute immediately, or **`[ ✎ Put on Prompt Ctrl+E ]`** to drop the command onto your Zsh prompt for review/editing.

![zsh-suggestd Visual Flag Checkboxes](https://raw.githubusercontent.com/Andrew-Smith-93/zsh-suggestd/main/docs/screenshots/03-builder-flags.png)

### 4. Built-in Safety Cautions & 2-Step Execution Guard

Commands involving recursive deletion (`rm -rf`), raw disk/partition writes (`dd`, `mkfs*`, `wipefs`, `fdisk`), history-rewriting Git commands, `curl | sh`, or `sudo` immediately show a yellow **`⚠ CAUTION`** banner explaining the risk.

High-risk commands and AI-generated commands flagged by the safety detector also enforce a **2-step Run confirmation guard**—pressing `Ctrl+R` once arms `[ ⚠ Confirm Run! Ctrl+R ]` without running, giving you a chance to double-check or hit `Ctrl+E` to inspect it safely on your prompt first.

![zsh-suggestd Safety Warning and Two-Step Confirmation Guard](https://raw.githubusercontent.com/Andrew-Smith-93/zsh-suggestd/main/docs/screenshots/04-safety-guard.png)

### 5. Optional `Ask AI` Mode (`Ctrl+A`) — Local Ollama or Cloud Providers

Inside the TUI, press **`Ctrl+A`** (or switch to **`✦ Ask AI`** / click the inline fallback row when searching) and describe what you want in plain English.

`zsh-suggestd` returns **one single-line command**, updates the Command Bar, explains what every flag does under **`How this works:`**, and lets you **`[ Customize in Builder ]`**, **`[ ▶ Run Now ]`**, or **`[ ✎ Put on Prompt ]`**. Works automatically with local **Ollama** (zero config) or your own API key.

![zsh-suggestd Ask AI Prompt Mode](https://raw.githubusercontent.com/Andrew-Smith-93/zsh-suggestd/main/docs/screenshots/05-ask-ai.png)

### 6. Inline Preset Ghost-Text Autocomplete & Quick Cycling (`Alt+J` / `Alt+K`)

Even without opening the TUI, the background `zsh-suggestd` daemon powers fast, **history-free** completion right on your command line:
- **Preset Ghost Text (`zsh-autosuggestions`):** If `zsh-autosuggestions` is loaded before `zsh-suggestd`, `ZSH_AUTOSUGGEST_STRATEGY=(suggestd)` fills ghost text strictly from real flags, subcommands, completions, and dynamic targets—never from past shell typos.
- **Inline Flag & Subcommand Cycling:** Press **`Alt+↓`** / **`Alt+J`** (or **`Alt+↑`** / **`Alt+K`**) at any time to cycle through preset flags and subcommands directly on your prompt with a one-line explanation underneath (`Alt+O` undoes the cycle). Both the TUI (`Ctrl+Space`) and inline cycling work standalone even without `zsh-autosuggestions` or Oh My Zsh.

---

## Features Summary

- **Zero external crate dependencies:** Compiles offline cleanly using Rust `std`.
- **Single-binary multi-shell distribution:** Includes `zsh-suggestd init <zsh|bash|fish|systemd|launchd>` so `cargo install`, Homebrew, AUR, and Nix flake installs work out of the box with no extra checkout required.
- **Cross-OS, distro & terminal adaptive:** Supports Linux (glibc/musl, WSL2), macOS, and BSD (`termios`/`TIOCGWINSZ`, `SIGWINCH` live resize, Homebrew/MacPorts/Nix/Snap/Flatpak/Termux paths, light & dark terminal themes, `NO_COLOR`, `--ascii`, CJK/emoji display width, narrow panes down to `24x10`, Kitty `CSI u`, `modifyOtherKeys`, SGR & X10 mouse).
- **Rich offline completion & project providers:** Parses Zsh (`_arguments` + nested subcommand chains + inline `_describe`), Fish, and Bash completions, `--help` (including Python `argparse` & nested subcommands), and `man` pages—plus offline readers for SSH `config`/`Include`/`known_hosts`, systemd/OpenRC/launchd units, Git branches/tags/remotes, `compose.yml`, `kubeconfig`, `Makefile`/`GNUmakefile`, `justfile`, `Taskfile.yml`, `Cargo.toml`, `package.json`, `deno.json`, and `pyproject.toml`.
- **Sub-millisecond Zsh IPC & customization:** Uses `zsh/net/socket` (`zsocket`) with async `SYNC_ENV` for interactive `PATH`/`fpath`, preserves existing `ZSH_AUTOSUGGEST_STRATEGY` entries (override with `ZSH_SUGGESTD_OVERRIDE_STRATEGY=1`), supports `zsh-vi-mode`, optional CLI fallback (`ZSH_SUGGESTD_CLI_FALLBACK=1`), `ZSH_SUGGESTD_DISABLE_KEYBINDS=1`, and configurable key variables (`ZSH_SUGGESTD_TUI_KEY`, `ZSH_SUGGESTD_NEXT_KEY`, `ZSH_SUGGESTD_PREV_KEY`).

---

## AI Providers (`Ctrl+A` / `✦ Ask AI`)

`Ask AI` auto-detects whichever backend you already have configured—everything else in `zsh-suggestd` works 100% offline with no AI setup:

| Backend | How to Enable | Default Model |
|---|---|---|
| **Ollama (local or HTTPS)** | `ollama serve` on `127.0.0.1:11434`, or `OLLAMA_HOST=https://...` | Auto-selects best installed model |
| **LM Studio / llama.cpp / vLLM** | Auto-detects LM Studio on `127.0.0.1:1234`, or `AI_PROVIDER=lmstudio|llamacpp|vllm` | `local-model` / `default` |
| **Google Gemini** | `export GEMINI_API_KEY=...` (or `GOOGLE_API_KEY`) | `gemini-2.5-flash` |
| **OpenAI** | `export OPENAI_API_KEY=...` (supports `OPENAI_BASE_URL` & `o1`/`o3`/`o4`/`gpt-5`) | `gpt-4o-mini` |
| **Anthropic Claude** | `export ANTHROPIC_API_KEY=...` | `claude-haiku-4-5` |
| **Groq / OpenRouter** | `export GROQ_API_KEY=...` / `export OPENROUTER_API_KEY=...` | `llama-3.3-70b-versatile` / `openai/gpt-4o-mini` |
| **DeepSeek / Mistral / xAI / Together / GitHub Models** | `DEEPSEEK_API_KEY`, `MISTRAL_API_KEY`, `XAI_API_KEY`, `TOGETHER_API_KEY`, `GITHUB_MODELS_TOKEN` | Provider default |
| **Custom URL** | `export ZSH_SUGGESTD_AI_URL=...` (HTTPS required for remote URLs) | `default` (or override) |

Override defaults anytime via environment variables or `${XDG_CONFIG_HOME:-$HOME/.config}/zsh-suggestd/config` (or `ai.conf`, `KEY=VALUE`):
- `ZSH_SUGGESTD_AI_PROVIDER` / `AI_PROVIDER` (`ollama`, `lmstudio`, `llamacpp`, `vllm`, `gemini`, `openai`, `anthropic`, `groq`, `openrouter`, `deepseek`, `mistral`, `xai`, `together`, `github`, `custom`)
- `ZSH_SUGGESTD_AI_MODEL` / `AI_MODEL` (e.g. `llama3.2`, `gpt-4o`, `o3-mini`, `gemini-2.5-pro`)
- `ZSH_SUGGESTD_AI_URL` / `AI_URL` / `OPENAI_BASE_URL` (must be `https://` for remote endpoints; `http://` is restricted to loopback)
- `ZSH_SUGGESTD_AI_KEY` / `AI_API_KEY` (optional Bearer key for custom OpenAI-compatible endpoints)
- `OLLAMA_HOST` (e.g. `127.0.0.1:11434` or `https://ollama.example.com`)

If you store API keys in `~/.config/zsh-suggestd/config`, lock file permissions so other local users cannot read them:

```sh
mkdir -p ~/.config/zsh-suggestd && chmod 700 ~/.config/zsh-suggestd
touch ~/.config/zsh-suggestd/config && chmod 600 ~/.config/zsh-suggestd/config
```

---

## Privacy & Security

- **100% offline by default:** Command indexing, completion parsing, `--help` / `man` inspection, guided walkthroughs, plain-English explanations, safety checks, and inline suggestions run locally with zero network requests and zero telemetry. `~/.zsh_history` is never modified or uploaded.
- **What `Ask AI` sends (and when):** Network requests occur **only** when you explicitly submit a prompt in `Ask AI` (`Ctrl+A`). Only your natural-language prompt, OS name (`Linux` or `macOS`), and current working directory (`cwd`) are sent to your configured local Ollama server or HTTPS AI provider. Shell history, environment variables, and file contents are never sent.
- **Transport & credential hygiene:** Remote AI endpoints require HTTPS (`curl --proto =https --proto-redir =https`), and API keys are passed via a temporary `0600` `curl -K` config inside a verified `0700` user-owned runtime directory (deleted on drop) so secrets never appear in `ps`.
- **Execution guardrails & local trust boundaries:** Daemon sockets and `~/.cache/zsh-suggestd` caches enforce `0700`/`0600` UID-verified permissions, automatic `--help` probing is restricted to canonicalized non-writable system directories, terminal/Zsh framing strips ANSI/control/bidi sequences, and dangerous or flagged AI commands require two-step `Run Now` confirmation. See [SECURITY.md](https://github.com/Andrew-Smith-93/zsh-suggestd/blob/main/SECURITY.md) for the full security model.

---

## Keybindings

| Shortcut | Action |
|---|---|
| `Ctrl + Space` | Open **Visual Command Builder TUI** (mouse + keyboard) |
| `Ctrl + A` | Inside TUI: Jump straight to **Ask AI** (`✦ Ask AI`) |
| `Tab` / `Shift + Tab` | Switch category tabs in picker; toggle checkboxes in Options |
| `Ctrl + R` / `Ctrl + E` | Inside TUI: **`Run Now`** (2-step on high-risk/AI commands) / **`Put on Prompt`** (`Esc` cancels) |
| `Alt + ↓` / `Alt + J` | Cycle **next** preset flag/subcommand inline on the prompt |
| `Alt + ↑` / `Alt + K` | Cycle **previous** preset flag/subcommand inline |
| `Alt + O` | Undo inline cycle step |

---

## CLI Subcommands

- `zsh-suggestd init <zsh|bash|fish|systemd|launchd>` — print shell plugin integration, systemd user unit, or macOS LaunchAgent plist
- `zsh-suggestd tui [--shell <zsh|bash|fish>] [--ascii] [--no-color] [--cwd <dir>] [--initial <buf>]` — launch the interactive visual Command Builder TUI
- `zsh-suggestd daemon` — run the Unix-socket suggestion & lookup daemon
- `zsh-suggestd status` — print daemon stats (`commands`, `specs_cached`, `uptime_s`, `socket`)
- `zsh-suggestd reload` — rebuild command & `apropos` index and clear spec caches
- `zsh-suggestd suggest [--cwd <dir>] <buffer>` — query passive preset inline suggestion
- `zsh-suggestd list [--cwd <dir>] <buffer>` — list all preset subcommands/targets/flags for buffer
- `zsh-suggestd explain <buffer>` — print plain-English explanation of a command / pipeline / chain
- `zsh-suggestd safety <buffer>` — print safety caution message if buffer contains destructive/elevated commands
- `zsh-suggestd --version` / `zsh-suggestd --help` — show version or usage summary

---

## Uninstall

**If installed via Cargo:**

```sh
pkill -u "$(id -u)" -f '[z]sh-suggestd daemon' 2>/dev/null || true
systemctl --user disable --now zsh-suggestd.service 2>/dev/null || true
rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/zsh-suggestd.service"
cargo uninstall zsh-suggestd
```

Then remove the `eval "$(zsh-suggestd init zsh)"` line from `${ZDOTDIR:-$HOME}/.zshrc`.

**If installed from source (`./install.sh`):**

```sh
./install.sh --uninstall
```

Optionally remove cached specs and config:

```sh
rm -rf ~/.cache/zsh-suggestd ~/.config/zsh-suggestd
```

## License

[MIT](https://github.com/Andrew-Smith-93/zsh-suggestd/blob/main/LICENSE)
