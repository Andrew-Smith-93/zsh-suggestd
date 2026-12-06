# Security Policy

## Reporting a Vulnerability

If you find a security issue (such as shell injection, socket permission bypass, terminal escape injection, or credential exposure), report it privately through GitHub Security Advisories for `Andrew-Smith-93/zsh-suggestd` rather than opening a public issue.

## Security and Privacy Model

`zsh-suggestd` runs **offline by default** and enforces strict local trust boundaries for socket IPC, probing, terminal output, and optional AI calls.

### 1. Offline Operation and History Isolation

- Command indexing, completion parsing, bounded `--help` and `man` extraction, guided walkthroughs, plain-English explanations, safety warnings, and inline suggestions run locally without network requests or telemetry.
- Shell history files (`~/.zsh_history`, `~/.bash_history`, Fish history) are never modified, read for suggestions, or transmitted.

### 2. Optional `Ask AI` Network Boundary

- Network requests happen only when you open `Ask AI` (`Ctrl+A`) and submit a prompt.
- Requests include only your prompt text, OS/distro/init summary, active shell name (`zsh`, `bash`, or `fish`), and current working directory (`cwd`). Shell history, unrelated environment variables, and file contents are never sent.
- Remote endpoints (including remote `OLLAMA_HOST` and `OPENAI_BASE_URL`) require HTTPS via `curl --proto =https --proto-redir =https --max-redirs 0`. Plaintext `http://` is limited to loopback addresses (`127.0.0.1`, `localhost`, `::1`).
- Headers and URLs for `curl` are validated against control, quote, and backslash injection and written to a `0600` temporary `-K` file created with `O_CREAT | O_EXCL` inside a verified `0700` runtime directory, then deleted on drop so credentials never appear in process arguments (`ps`).
- Keep API keys in `${XDG_CONFIG_HOME:-~/.config}/zsh-suggestd/config` (or `ai.conf`) with `0700` directory and `0600` file permissions.

### 3. Unix Socket and Cache Permissions

- The daemon uses `$XDG_RUNTIME_DIR/zsh-suggestd.sock` only when `$XDG_RUNTIME_DIR` is verified to be an existing, non-symlink directory owned by the current UID with mode `0700` (group/other bits zero). Otherwise it falls back to `/tmp/zsh-suggestd-$UID/daemon.sock` inside a verified `0700` user-owned directory, binding the socket with mode `0600` under a `flock` lockfile.
- Clients verify the same non-symlink, UID, and permission checks before connecting or querying. Daemon request lines are capped at 64 KiB, client responses at 4 MiB, and concurrent socket connections at 64.
- Disk caches under `${XDG_CACHE_HOME:-~/.cache}/zsh-suggestd/v1` use `0700` directories and `0600` files created with `O_CREAT | O_EXCL`, verified on read for regular-file status, ownership, non-writability, and a 1 MiB size limit.

### 4. Probing, Shell Quoting, and Execution Guardrails

- Automatic `--help` / `-h` probing runs only for regular binaries located in canonicalized, non-group/world-writable system and package directories (`root` or current UID owned depending on tier; user-writable folders such as `~/.local/bin` and `$PWD` are excluded by default). You can opt specific trusted directories into probing with `ZSH_SUGGESTD_TRUSTED_PROBE_DIRS` (`TRUSTED_PROBE_DIRS` in config), which still enforces canonical non-symlink `uid` and mode `0o022 == 0` checks.
- Subprocess `--help` probes execute with `.current_dir("/")` and strip dynamic linker and shell startup variables (`LD_PRELOAD`, `LD_LIBRARY_PATH`, `DYLD_INSERT_LIBRARIES`, `BASH_ENV`, `ENV`, `ZDOTDIR`, etc.).
- Local provider file reads (`/etc/hosts`, `~/.ssh/config`, `Makefile`, `package.json`, `Cargo.toml`, etc.) verify regular files before and after opening and bound reads cleanly.
- Walkthrough builders allowlist fixed choice values, validate port numbers (`1..=65535`), quote dynamic arguments, and prefix `--` / `./` where needed to prevent flag injection.
- Rendered terminal text and shell `RUN`/`EDIT` handoffs strip ANSI CSI/OSC sequences, control characters, and Unicode bidirectional controls. Zsh and Bash/Fish hooks reject embedded newlines or control characters before execution, downgrade `RUN` to prompt insertion if non-whitespace text follows the cursor (`$RBUFFER`), and require a second confirmation (`Ctrl+R` twice) before running high-risk `CAUTION` commands or safety-flagged AI suggestions.
