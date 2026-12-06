# Usage Guide

This guide covers everyday use of `zsh-suggestd` across the interactive Command Builder TUI, Guided Walkthroughs, Ask AI, inline Zsh completion/cycling, Bash/Fish support, and CLI commands.

---

## 1. Visual Command Builder TUI

Launch the TUI anytime with `Ctrl+Space` inside Zsh, Bash, or Fish, or manually with:

```sh
zsh-suggestd tui
```

### Layout and Controls

1. **Pinned Command Bar (top):** Displays the command you are assembling with colorized tokens, a live plain-English summary underneath, clickable `[ ↶ Undo ]` and `[ ✕ Clear ]` buttons on the right, and a yellow `⚠` safety warning banner if the command performs destructive or privileged actions.
2. **Tabs & Search Bar:** Filter across 6 tabs:
   - `★ Popular`: High-frequency tools (`ls`, `eza`, `cd`, `cp`, `mv`, `rm`, `find`, `rg`, `git`, `curl`, `ssh`, `systemctl`, `docker`, etc.)
   - `✦ Guided`: All 20 step-by-step interactive task wizards
   - `✦ Ask AI`: Natural-language command generator (`Ctrl+A` jumps here directly)
   - `Files`: File, folder, archive, disk, and permission tools
   - `System`: Processes, services, logs, ports, hardware, packages, and containers
   - `All`: Every indexed command and builtin on your system
3. **Progressive Disclosure:** Lists start with the top 6 matches so the screen stays uncluttered. Press `▾ Show all` (or click it) to view every match.
4. **Bottom Finish Bar:** Once a command is built:
   - **`Ctrl+R` / `[ ▶ Run Now ]`**: Returns the command and runs it immediately (two-step confirmation applies if flagged).
   - **`Ctrl+E` / `[ ✎ Put on Prompt ]`**: Places the command on your shell line so you can inspect or edit it before pressing Enter.
   - **`Esc`**: Steps back one screen, or cancels on the root screen without altering your shell prompt.

---

## 2. Typo-Tolerant Goal Search and Guided Walkthroughs

From the opening screen, type what you want to do in plain English (typos like `fnd big fil`, `unzp`, `kil port`, or `chck dsk` still match). Guided Walkthroughs walk through short prompts with live previews, file pickers, SSH hosts, and service units.

### Included Guided Walkthroughs (20)

| Category | Walkthrough | Commands / OS Adaptation |
|---|---|---|
| **Files & Search** | Find files by name | `find <dir> -name ...` |
| | Find big / large files | `find <dir> -type f -size +...` |
| | Search words inside files | `rg` (or `grep` fallback if `rg` is not installed) |
| | Copy a file or folder | `cp -Rv -- ...` |
| | Move or rename a file/folder | `mv -v -- ...` |
| | Delete a file or folder | `rm -iv` / `rm -rvi` / `rm -rf` |
| | Check disk space & folder sizes | `du -sh ./*` / `du ... | sort -nr` / `df -h` |
| **Archives** | Unzip or extract an archive | `unzip`, `tar`, `7z`, `zstd` pipeline (`bsdtar` safe on macOS) |
| | Zip or compress a folder | `tar -czvf` or `zip -r` |
| **Network & APIs** | Download a file from URL | `curl -fL -O -- ...` |
| | Test an HTTP / REST API | `curl -X <METHOD> ...` with optional `jq` formatting |
| | Check open ports or stop app on port | `ss -tulpn` / `lsof` / `kill` (numeric port validation `1..=65535`) |
| | Connect to a remote server (SSH) | `ssh` using hosts from `~/.ssh/config` + `known_hosts` |
| | Send a file to a remote server | `scp -- <local> <host:dest>` |
| **System & Services** | Stop / kill a frozen app | `pkill -TERM` / `pkill -9` |
| | Start, stop, or restart a service | `systemctl`, `brew services`, `rc-service` (Alpine), or `launchctl` (macOS) |
| | Check system or service logs | `journalctl` or macOS `log show` / `log stream` |
| | Watch a log file update live | `tail -f -- <file>` |
| | Install or update system packages | Auto-detects `apt`, `pacman`, `dnf`, `brew`, `zypper`, or `apk` |
| **Git** | Save, check, or push Git changes | `git status`, `git add -A && git commit`, `... && git push`, `git log` |

---

## 3. Customizing in the Builder Hub

When you select a command instead of finishing a walkthrough, the Builder Hub offers context-sensitive steps:

- **Pick Subcommand / Action:** For multi-action CLIs (`git`, `docker`, `systemctl`, `cargo`, `kubectl`, `apt`, `brew`), pick top-level and nested subcommands (such as `docker compose up`).
- **Add Options (Checkboxes):** Move with `↑` / `↓`, press **`Tab`** (or click) to toggle `[✓]` on as many flags as needed, type to filter descriptions, then press **`Enter`** on `Apply` to append them cleanly. If a flag requires a value (`curl -X`, `git checkout -b`), the Builder offers known preset values or prompts you immediately.
- **Pick Dynamic Targets:** Automatically extracts project and host targets from your local environment without running slow subprocesses:
  - **SSH / SCP (`ssh`, `scp`, `rsync`, `sftp`):** `~/.ssh/config` (including `Include` files), `~/.ssh/known_hosts`, `/etc/hosts`
  - **Services (`systemctl`, `journalctl`, `rc-service`, `launchctl`):** Systemd user/system unit files, OpenRC `/etc/init.d`, macOS LaunchAgents/LaunchDaemons
  - **Git (`git` subcommands & branches/tags):** Local branches, remote branches, tags, remotes from `.git/refs` and `.git/packed-refs`
  - **Containers & K8s (`docker`, `docker compose`, `kubectl`):** Service names from `compose.yml`/`docker-compose.yml`, contexts and namespaces from `KUBECONFIG` / `~/.kube/config`
  - **Build & Task Runners:** `Makefile`/`GNUmakefile` targets (`make`), `package.json` scripts (`npm`/`pnpm`/`yarn`/`bun`), `deno.json` tasks (`deno`), `justfile` recipes (`just`), `Taskfile.yml` tasks (`task`), `Cargo.toml` bins/examples (`cargo`), and `pyproject.toml` `[project.scripts]` / `[tool.poetry.scripts]`
- **Add File or Text:** Browse current-directory files and folders or enter a custom argument (the top row always reflects what you typed so `Enter` uses your exact text).
- **Chain or Save:** Pipe into a stdout filter (`|` switches the command menu to pipe-compatible tools like `rg`, `jq`, `sort`, `wc`, `less`, clipboard tools), chain commands (`&&`, `||`), or redirect stdout (`>`, `>>`).

---

## 4. Safety Cautions and 2-Step Confirmation Guard

`zsh-suggestd` scans the Command Bar tokens in real time for destructive or high-privilege operations, including:
- Low-level disk/partition commands (`dd`, `mkfs*`, `shred`, `wipefs`, `fdisk`, `gdisk`, `parted`, `blkdiscard`, `mkswap`, `lvremove`/`vgremove`/`pvremove`, `zpool`/`zfs destroy`)
- Redirects writing directly to `/dev/sd*`, `/dev/nvme*`, `/dev/vd*`, `/dev/hd*`, `/dev/mmcblk*`, `/dev/loop*`, `/dev/disk*`
- Recursive or forced deletion (`rm -rf`, `rm --recursive --force`, combined flags like `-rfv`, or `/bin/rm`) and non-recursive `rm`
- World-writable `chmod 777`/`a+rwx` and recursive `chmod -R` / `chown -R`
- Piping downloads directly to interpreters (`curl ... | sh`, `wget ... | bash`, `| python`, etc.)
- `git reset --hard`, `git push --force` / `-f`, `eval`, power commands (`reboot`, `poweroff`, `shutdown`, `halt`), and privilege wrappers (`sudo`, `doas`, `pkexec`)

When any `CAUTION:` trigger fires, or when an Ask AI command carries any safety warning, **`Run Now` (`Ctrl+R`) requires two presses**: the first changes the button to `[ ⚠ Confirm Run! Ctrl+R ]`; pressing `Ctrl+R` (or clicking it) a second time executes, while `Ctrl+E` drops it onto your prompt unexecuted.

---

## 5. Ask AI (`Ctrl+A`)

Press `Ctrl+A` inside the TUI (or select the `Ask AI: "<your query>"` row shown at the bottom of search results) to ask your configured model for a command.

- `zsh-suggestd` sends only your prompt, OS/distro/init summary, active shell name (`zsh`, `bash`, or `fish`), and current working directory.
- Press `Esc` while loading to cancel immediately.
- Once loaded, the screen displays the summary, `How this works:` flag breakdown, `[ Customize in Builder ]` (to open the AI command in the regular Builder Hub), `[ Ask Another ]`, `[ ▶ Run Now ]`, and `[ ✎ Put on Prompt ]`.
- If no Ollama instance or API key is detected, `Ask AI` displays a short offline setup note instead of stalling.

---

## 6. Inline Zsh Completion and Flag Cycling

When sourced in Zsh (`eval "$(zsh-suggestd init zsh)"`):

- **Ghost Text (`zsh-autosuggestions`):** By default, `zsh-suggestd` prepends `suggestd` to `ZSH_AUTOSUGGEST_STRATEGY` so preset completions come first (and sets `ZSH_AUTOSUGGEST_STRATEGY=(suggestd)` if unset). It never pulls typos from history and only suggests strict completions matching your exact prefix.
- **Inline Flag/Subcommand Cycling:** Without opening the full TUI:
  - Press `Alt+Down` or `Alt+J` to insert the next subcommand, flag, or dynamic target inline, with a short description shown beneath the prompt.
  - Press `Alt+Up` or `Alt+K` to step backward.
  - Press `Alt+O` to revert the cycled token back to what you originally typed.
- **Zero-Dependency Works Alone:** If you do not use `zsh-autosuggestions` or Oh My Zsh, `Ctrl+Space` and `Alt+J`/`Alt+K`/`Alt+O` still work via native Zsh ZLE widgets.

---

## 7. Bash and Fish Support

- **Bash:** `eval "$(zsh-suggestd init bash)"` binds `Ctrl+Space` (`\C-@` / `\C- `) to open the TUI with `--shell bash`. It auto-starts the background daemon on interactive shells and places or runs built commands via `READLINE_LINE`.
- **Fish:** `zsh-suggestd init fish | source` binds `ctrl-space` / `\c@` to launch `--shell fish`, updating or executing the command line via `commandline`.

---

## 8. CLI Subcommands

| Command | Purpose |
|---|---|
| `zsh-suggestd init <zsh\|bash\|fish\|systemd\|launchd>` | Print shell integration script, systemd user unit, or macOS LaunchAgent plist (embedding the active binary path where applicable) |
| `zsh-suggestd tui [--shell <zsh\|bash\|fish>] [--ascii] [--no-color] [--cwd <dir>] [--initial <buf>]` | Launch the interactive terminal Command Builder UI directly |
| `zsh-suggestd daemon` | Run the Unix-socket indexing and query daemon |
| `zsh-suggestd status` | Print `ok commands=<N> specs_cached=<M> uptime_s=<S> socket=<PATH>` (exits 1 if not running) |
| `zsh-suggestd reload` | Rebuild command/apropos index from PATH/fpath and clear cached command specs |
| `zsh-suggestd suggest [--cwd <dir>] <buffer>` | Query one inline preset suggestion (`<full_buf>\t<desc>\t<kind>\t<count>`) |
| `zsh-suggestd list [--cwd <dir>] <buffer>` | List matching subcommands, dynamic targets, and flags (up to 250 TSV rows) |
| `zsh-suggestd explain <buffer>` | Print plain-English summary of a command, pipeline, or chain |
| `zsh-suggestd safety <buffer>` | Print any safety warning for `<buffer>` (empty output if none) |
| `zsh-suggestd --version` (`-V`) | Print `zsh-suggestd <version>` |
| `zsh-suggestd --help` (`-h`) | Print CLI usage summary |
