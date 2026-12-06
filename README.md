# zsh-suggestd

[![Crates.io](https://img.shields.io/crates/v/zsh-suggestd.svg)](https://crates.io/crates/zsh-suggestd)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](https://github.com/Andrew-Smith-93/zsh-suggestd/blob/main/LICENSE)
[![Zero Dependencies](https://img.shields.io/badge/dependencies-0%20crates-brightgreen.svg)](#how-it-works)
[![Platforms](https://img.shields.io/badge/platform-Linux%20%7C%20macOS-informational.svg)](#install)

`zsh-suggestd` is a single-binary terminal command builder TUI and background preset autocomplete daemon written in zero-dependency Rust. It runs on Linux and macOS, supports Zsh, Bash, and Fish, and never reads or modifies your shell history.

---

## How It Works

Installing `zsh-suggestd` gives you two parts inside one compiled binary:

| Part | Trigger | Role |
|---|---|---|
| **Visual Command Builder TUI** | `Ctrl+Space` (or `zsh-suggestd tui`) | Interactive terminal UI (mouse + keyboard) for searching commands by plain-English goal, running guided multi-step builders, toggling flag checkboxes, chaining pipes/operators, and viewing safety cautions before executing. Supports Zsh, Bash, and Fish. |
| **Preset Autocomplete Daemon** | `zsh-suggestd daemon` (auto-started on shell startup) | Reads Zsh/Fish/Bash completions, bounded `--help`, `man` pages, and project files over a local Unix socket (`zsh/net/socket` in Zsh) to serve inline ghost text (`zsh-autosuggestions`) and flag cycling (`Alt+J` / `Alt+K`). |

Everything runs locally and offline by default. Network requests happen only when you open Ask AI (`Ctrl+A`) and submit a prompt.

---

## Install

Requirements: `zsh` (or `bash` / `fish`) and Rust (`cargo`) if installing from source or Cargo. `curl` is needed only for HTTPS AI endpoints.

### Cargo (`crates.io`)

```sh
cargo install zsh-suggestd
echo 'eval "$(zsh-suggestd init zsh)"' >> "${ZDOTDIR:-$HOME}/.zshrc"
```

For Bash (`~/.bashrc`) or Fish (`~/.config/fish/config.fish`):

```sh
# Bash
echo 'eval "$(zsh-suggestd init bash)"' >> ~/.bashrc

# Fish
echo 'zsh-suggestd init fish | source' >> ~/.config/fish/config.fish
```

On macOS and non-systemd Linux, shell startup handles launching the daemon automatically. On Linux systems with user systemd (or macOS LaunchAgents), you can optionally install a managed background service:

```sh
# Linux (systemd --user)
mkdir -p "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
zsh-suggestd init systemd > "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/zsh-suggestd.service"
systemctl --user daemon-reload
systemctl --user enable --now zsh-suggestd.service

# macOS (launchd)
mkdir -p ~/Library/LaunchAgents
zsh-suggestd init launchd > ~/Library/LaunchAgents/com.zsh-suggestd.daemon.plist
launchctl load -w ~/Library/LaunchAgents/com.zsh-suggestd.daemon.plist
```

### Build from Source (`./install.sh`)

```sh
git clone https://github.com/Andrew-Smith-93/zsh-suggestd.git
cd zsh-suggestd
./install.sh
```

Then open a new shell (or run `source "${XDG_CONFIG_HOME:-$HOME/.config}/zsh/zsh-suggestd.zsh"`) and press **`Ctrl+Space`**. `./install.sh` accepts `--shell <auto|zsh|bash|fish>` and `--no-service`.

<details>
<summary>Other install methods: Zsh plugin managers, Nix, Homebrew, AUR, and manual build</summary>

- **Oh My Zsh / Zinit / Zim / Sheldon / Antigen:** Source `zsh-suggestd.plugin.zsh` after installing the `zsh-suggestd` binary onto `$PATH`.
- **Nix Flake:** `nix build github:Andrew-Smith-93/zsh-suggestd` using [flake.nix](https://github.com/Andrew-Smith-93/zsh-suggestd/blob/main/flake.nix).
- **Homebrew / AUR templates:** See [packaging/homebrew/zsh-suggestd.rb](https://github.com/Andrew-Smith-93/zsh-suggestd/blob/main/packaging/homebrew/zsh-suggestd.rb) and [packaging/aur/PKGBUILD](https://github.com/Andrew-Smith-93/zsh-suggestd/blob/main/packaging/aur/PKGBUILD).
- **Manual build:**
  ```sh
  cargo test
  cargo build --release
  mkdir -p ~/.local/bin "${XDG_CONFIG_HOME:-$HOME/.config}/zsh"
  install -m 755 target/release/zsh-suggestd ~/.local/bin/zsh-suggestd
  install -m 644 contrib/zsh-suggestd.zsh "${XDG_CONFIG_HOME:-$HOME/.config}/zsh/zsh-suggestd.zsh"
  ```
  Then source `"${XDG_CONFIG_HOME:-$HOME/.config}/zsh/zsh-suggestd.zsh"` from `${ZDOTDIR:-$HOME}/.zshrc` (below Powerlevel10k instant prompt and `zsh-autosuggestions`, if installed).

</details>

---

## Walkthrough

### 1. Open the Builder (`Ctrl+Space`)

Press **`Ctrl+Space`** at any prompt. The Command Bar stays pinned at the top while you browse 6 tabs (`★ Popular`, `✦ Guided`, `✦ Ask AI`, `Files`, `System`, `All`). Each list shows 6 common entries first, with `▾ Show all` to expand the rest. Navigate with arrow keys, `Tab`, or mouse clicks.

![zsh-suggestd Home Screen](https://raw.githubusercontent.com/Andrew-Smith-93/zsh-suggestd/main/docs/screenshots/01-home.png)

### 2. Search by Goal (Typos Allowed) and Use Guided Walkthroughs

If you do not remember the command name or flags, type what you are trying to do (for example `fnd big fil`, `unzp`, or `kil port`). Fuzzy matching surfaces **20 interactive Guided Walkthroughs** with step-by-step choices, local file pickers, SSH hosts, and service units, adapting automatically to your package manager and init system.

![zsh-suggestd Typo Search and Guided Walkthrough](https://raw.githubusercontent.com/Andrew-Smith-93/zsh-suggestd/main/docs/screenshots/02-guided-walkthrough.png)

### 3. Build Commands with Flag Checkboxes, Targets, and Pipes

Pick any command to open the Builder Hub:
- **Add Options:** Check multiple flags (`Tab` or click), filter by keyword, and read plain-English flag summaries side by side.
- **Add File or Text / Dynamic Targets:** Insert local paths, `Makefile` targets, `package.json` scripts, SSH hosts, Git refs, Compose services, or systemd units without typing them by hand.
- **Chain or Save:** Pipe into another command (`|`), chain conditional steps (`&&`, `||`), or write output to a file (`>`, `>>`).

Use **`Ctrl+R` (`Run Now`)** to execute immediately or **`Ctrl+E` (`Put on Prompt`)** to drop the built command onto your shell line for review.

![zsh-suggestd Visual Flag Checkboxes](https://raw.githubusercontent.com/Andrew-Smith-93/zsh-suggestd/main/docs/screenshots/03-builder-flags.png)

### 4. Safety Cautions and 2-Step Confirmation Guard

Destructive or elevated commands (`rm -rf`, `dd`, `mkfs*`, `wipefs`, `fdisk`, `chmod 777`, `curl | sh`, `git push --force`, `sudo`) trigger a yellow **`⚠ CAUTION`** banner in the Command Bar.

High-risk commands and flagged AI results also enable a 2-step guard on **`Run Now`**: the first `Ctrl+R` switches the button to `[ ⚠ Confirm Run! Ctrl+R ]` without running anything, so you can press `Ctrl+R` again to confirm or `Ctrl+E` to inspect the command on your prompt.

![zsh-suggestd Safety Warning and Two-Step Confirmation Guard](https://raw.githubusercontent.com/Andrew-Smith-93/zsh-suggestd/main/docs/screenshots/04-safety-guard.png)

### 5. Optional Ask AI (`Ctrl+A`)

Press **`Ctrl+A`** (or pick `✦ Ask AI`) and enter a plain-English request. `zsh-suggestd` queries your configured local Ollama instance or HTTPS API provider, displays one shell command in the Command Bar, breaks down each flag under `How this works:`, and lets you customize it further in the Builder before running.

![zsh-suggestd Ask AI Prompt Mode](https://raw.githubusercontent.com/Andrew-Smith-93/zsh-suggestd/main/docs/screenshots/05-ask-ai.png)

### 6. Inline Ghost Text and Flag Cycling (Zsh)

While typing normally in Zsh, the daemon feeds preset-only suggestions to `zsh-autosuggestions` (`ZSH_AUTOSUGGEST_STRATEGY=(suggestd)`) and lets you cycle flags and subcommands directly inline with **`Alt+J` / `Alt+K`** (or `Alt+Down` / `Alt+Up`, and **`Alt+O`** to undo). Both the TUI (`Ctrl+Space`) and inline cycling work even if `zsh-autosuggestions` or Oh My Zsh is not installed.

---

## Keybindings

| Shortcut | Context | Action |
|---|---|---|
| `Ctrl + Space` | Zsh / Bash / Fish | Open the Command Builder TUI (`emacs`, `viins`, `vicmd` in Zsh) |
| `Ctrl + A` | Inside TUI | Open `✦ Ask AI` |
| `Tab` / `Shift + Tab` | Inside TUI | Switch category tabs, or toggle option checkboxes |
| `Ctrl + R` / `Ctrl + E` | Inside TUI | Run built command now (2-step if flagged) / Put on prompt (`Esc` cancels) |
| `Alt + Down` / `Alt + J` | Zsh prompt | Cycle next preset flag or subcommand inline |
| `Alt + Up` / `Alt + K` | Zsh prompt | Cycle previous preset flag or subcommand inline |
| `Alt + O` | Zsh prompt | Undo last inline cycle edit |

---

## Documentation

- [Usage Guide](https://github.com/Andrew-Smith-93/zsh-suggestd/blob/main/docs/USAGE.md): Full TUI walkthrough, all 20 guided tasks, dynamic providers, Bash/Fish support, and CLI reference
- [Configuration](https://github.com/Andrew-Smith-93/zsh-suggestd/blob/main/docs/CONFIGURATION.md): Environment variables, `~/.config/zsh-suggestd/config`, AI provider precedence, keybinding overrides, and service setup
- [Architecture](https://github.com/Andrew-Smith-93/zsh-suggestd/blob/main/docs/ARCHITECTURE.md): Completion/help/man pipeline, socket IPC protocol, cache format, providers, and raw TTY layer
- [Troubleshooting](https://github.com/Andrew-Smith-93/zsh-suggestd/blob/main/docs/TROUBLESHOOTING.md): `Ctrl+Space` conflicts, daemon diagnostics, WSL indexing, ASCII/color fallback, and AI debugging
- [Security Policy](https://github.com/Andrew-Smith-93/zsh-suggestd/blob/main/SECURITY.md): Offline guarantees, TLS/credential handling, socket permissions, probe trust boundaries, and reporting

---

## Uninstall

**If installed via Cargo:**

```sh
pkill -u "$(id -u)" -f '[z]sh-suggestd daemon' 2>/dev/null || true
systemctl --user disable --now zsh-suggestd.service 2>/dev/null || true
rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/zsh-suggestd.service"
rm -f ~/Library/LaunchAgents/com.zsh-suggestd.daemon.plist
cargo uninstall zsh-suggestd
```

Then remove the `eval "$(zsh-suggestd init ...)"` line from your shell config (`~/.zshrc`, `~/.bashrc`, or `~/.config/fish/config.fish`).

**If installed from source (`./install.sh`):**

```sh
./install.sh --uninstall
```

To also remove cached specs and optional config files:

```sh
rm -rf "${XDG_CACHE_HOME:-$HOME/.cache}/zsh-suggestd" "${XDG_CONFIG_HOME:-$HOME/.config}/zsh-suggestd"
```

## License

[MIT](https://github.com/Andrew-Smith-93/zsh-suggestd/blob/main/LICENSE)
