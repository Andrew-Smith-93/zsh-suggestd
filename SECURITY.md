# Security Policy

## Reporting a Vulnerability

If you discover a security issue (such as shell injection, privilege/socket boundary bypass, terminal escape injection, or credential exposure), please report it privately via GitHub Security Advisories for `Andrew-Smith-93/zsh-suggestd` rather than opening a public issue.

## Security & Privacy Model

`zsh-suggestd` is designed to operate **offline by default** while handling shell commands and optional AI credentials safely:

### 1. Offline Default & History Isolation
- Command indexing, completion parsing, `--help`/`man` extraction, guided walkthroughs, command explanations, and safety warnings run 100% locally without network activity.
- `~/.zsh_history` is never modified, parsed for suggestions, or transmitted.

### 2. Optional `Ask AI` Network Boundary
- Network requests occur **only** when the user explicitly invokes `Ask AI` (`Ctrl+A` or selecting an AI query in the TUI).
- Only the user's prompt, OS/distro/init platform summary, active shell name, and current working directory path (`cwd`) are included in the request. Shell history, environment variables, and file contents are never sent.
- Remote AI endpoints (including remote `OLLAMA_HOST` and `OPENAI_BASE_URL`) require HTTPS (`curl --proto =https --proto-redir =https`). Plaintext `http://` is strictly restricted to loopback hosts (`127.0.0.1`, `localhost`, `::1`).
- Credentials passed to `curl` are written to a temporary `0600` `-K` config file created with `O_CREAT | O_EXCL` inside a verified `0700` user-owned runtime directory and deleted on drop, keeping API keys out of process arguments (`ps`).
- Store any API keys in `${XDG_CONFIG_HOME:-~/.config}/zsh-suggestd/config` (or `ai.conf`) with `chmod 700 ~/.config/zsh-suggestd` and `chmod 600 ~/.config/zsh-suggestd/config`.

### 3. Unix Socket & Disk Cache Trust Boundaries
- The daemon prefers `$XDG_RUNTIME_DIR/zsh-suggestd.sock` only when `XDG_RUNTIME_DIR` is verified to be an existing, non-symlink, user-owned `0700` directory; otherwise it uses `/tmp/zsh-suggestd-$UID/daemon.sock` inside a verified `0700` user-owned non-symlink directory with `0600` socket permissions.
- Both client and server verify non-symlink and UID ownership checks before connecting or binding, and socket reads are bounded.
- Spec caches under `${XDG_CACHE_HOME:-~/.cache}/zsh-suggestd` use `0700` directory and `0600` file permissions.

### 4. Probing, Quoting & Execution Guardrails
- Automatic `--help` / `-h` probing runs only for binaries inside trusted non-writable system directories (`root`/owner-only, never user-writable `~/.local/bin` or CWD). Additional directories may be explicitly opted into via `ZSH_SUGGESTD_TRUSTED_PROBE_DIRS` (or `TRUSTED_PROBE_DIRS` in config), and still enforce canonicalized, non-symlink, non-group/world-writable directory checks.
- Guided walkthrough builders strictly allowlist choice values, validate numeric ports (`1..=65535`), quote dynamic arguments, and guard leading `-` arguments to prevent option injection.
- Terminal output and Zsh `RUN`/`EDIT` handoffs strip ANSI CSI/OSC/control characters, reject embedded newlines/control characters before `zle accept-line`, and require explicit two-step confirmation before running high-risk or AI-generated commands flagged by the safety detector.
