# Architecture

`zsh-suggestd` compiles to a single zero-dependency Rust binary using only the standard library (`std`) plus minimal C FFI calls (`tcgetattr`, `tcsetattr`, `cfmakeraw`, `ioctl`, `poll`, `signal`, `raise`, `write`, `getuid`, `umask`, `flock`).

---

## High-Level Overview

```text
  Zsh / Bash / Fish Prompt
    │
    ├─ Normal keystrokes (Zsh) ──► zsh/net/socket (zsocket, zero forks) ──┐
    │                                                                      ▼
    ├─ Alt+J / Alt+K (Zsh cycling) ──► zsh/net/socket ───────────► zsh-suggestd daemon
    │                                                              (SuggestEngine + Cache)
    └─ Ctrl+Space ──► zsh-suggestd tui (/dev/tty raw mode) ────────────────┘
                             │
                             └─► Ctrl+A Ask AI (only when invoked) ──► Ollama / HTTPS API
```

---

## Module Map

| Module | Responsibility |
|---|---|
| `src/main.rs` | CLI entrypoint, `init <zsh\|bash\|fish\|systemd\|launchd>` template emission, `tui`/`daemon`/`status`/`reload`/`suggest`/`list`/`explain`/`safety` handlers |
| `src/server.rs` | Secure Unix-socket listener (`bind_secure_socket` with `flock` lock and `0600` mode), UID/non-symlink verification, 64-client cap, bounded TSV request/response handling |
| `src/engine.rs` | `SuggestEngine`: command/flag/subcommand merge pipeline, multi-level subcommand traversal, short-flag cluster unpacking, plain-English explanations, disk spec cache |
| `src/index.rs` | Discovers executables (`$PATH`, Homebrew, Nix, Termux), Zsh/Fish/Bash completions, `apropos` summaries (Linux man-db & BSD/macOS fallback), and compressed `man` pages |
| `src/lexer.rs` | Shell-aware tokenizer for buffers containing quotes, escapes, env assignments (`VAR=val cmd`), pipelines/chains (`\|`, `&&`, `\|\|`, `;`), wrappers (`sudo`, `env`), and used flags |
| `src/providers.rs` | In-process readers for SSH hosts (`config`/`Include`/`known_hosts`, `/etc/hosts`), systemd/OpenRC/launchd units, Git refs, Compose services, `kubeconfig`, `Makefile`, `justfile`, `Taskfile.yml`, `Cargo.toml`, `package.json`, `deno.json`, and `pyproject.toml` |
| `src/categories.rs` | Command categories, curated command descriptions, stdin-accepting flags (`Pipe Into`), and safety warning matcher (`safety_warning`) |
| `src/curated_specs.rs` | High-signal curated option/subcommand descriptions and value enums (`curl -X`, `find`, `apt`, `systemctl`, `git`, `docker`, etc.) |
| `src/parsers/*` | Preset extractors for Zsh `_arguments`/`_describe` (`zsh_comp.rs`), Fish `complete` (`fish_comp.rs`), Bash `case`/`compgen`/`COMPREPLY` (`bash_comp.rs`), `--help`/`-h`/`argparse` (`help_text.rs`), and `man` pages (`man_page.rs`) |
| `src/model.rs` | Data structures, TSV serialization/deserialization, ANSI escape & bidirectional-control stripping, `sanitize_field` vs `sanitize_command_line` |
| `src/tui/tty.rs` | Cross-platform raw TTY layer (`Termios` layouts for Linux and 64-bit macOS, Kitty CSI `u`, xterm `modifyOtherKeys`, SGR/X10 mouse, bracketed paste, signal-safe cleanup) |
| `src/tui/state.rs` | TUI view states, typo-tolerant ranking, shell quoting (`shell_quote_arg`), flag selection state, command pill parsing |
| `src/tui/walkthroughs.rs` | 20 interactive Guided Walkthroughs with OS-aware builders, numeric port checking, choice allowlisting, and Damerau-Levenshtein fuzzy matcher |
| `src/tui/render.rs` | Synchronized ANSI frame renderer, Command Bar, Finish Bar, hitboxes, `--ascii` / `NO_COLOR` adaptation |
| `src/tui/ai.rs` | Multi-provider Ask AI client, pure-`std` JSON parser (`JsonVal`), loopback HTTP & `curl -K` (`0600` temp file) HTTPS transport |
| `src/tui/mod.rs` | Interactive event loop, mouse hit testing, Ask AI worker polling, and 2-step dangerous command execution guard |

---

## Spec Resolution Pipeline (`SuggestEngine::get_spec`)

When resolving options and subcommands for `(cmd, subcmd)`:

1. **In-memory caches:** Checks `spec_cache` and a 10-minute `negative_cache` (so unknown/optionless tools are not re-probed repeatedly).
2. **Disk cache:** Checks `${XDG_CACHE_HOME:-$HOME/.cache}/zsh-suggestd/v1/<key>.tsv` (verifying non-symlink regular file owned by current UID, mode `<= 0600`, max 1 MiB, and matching executable `mtime`).
3. **Completion files:** Parses matching Zsh (`_cmd`), Fish (`cmd.fish`), and Bash completion scripts without running arbitrary completion code.
4. **Bounded `--help` probe:** If the executable resolves inside a canonicalized, non-writable trusted directory, runs `--help` / `-h` (or `<subcmd> --help`) with `.current_dir("/")` and a scrubbed environment, capped by output size and time.
5. **Curated supplement & `man` fallback:** Merges concise curated descriptions (`curated_specs.rs`) and falls back to `man_page::probe_man_page` when fewer than 3 flags were found.
6. **Atomic persist:** Writes the resulting `CmdSpec` atomically via a `0600` `O_CREAT | O_EXCL` temp file and `rename`.

For nested subcommands (such as `docker -H ... compose up`), `resolve_subcommand_chain` walks positional non-flag arguments (skipping value arguments consumed by known value-taking flags) and resolves cached child specs step by step (`docker` -> `docker__compose` -> `docker__compose__up`).

---

## Unix Socket IPC and Limits

- **Socket path:**
  1. `${XDG_RUNTIME_DIR}/zsh-suggestd.sock` if `$XDG_RUNTIME_DIR` is set, exists, is not a symlink, is owned by the current UID, and has mode `0700` (`mode & 0o077 == 0`).
  2. Otherwise `/tmp/zsh-suggestd-$UID/daemon.sock` inside a `0700` user-owned directory, bound under `umask(0o177)` and `flock`.
- **Bounds:**
  - `MAX_REQUEST_BYTES`: `64 KiB` per request line
  - `MAX_RESPONSE_BYTES`: `4 MiB` per client response
  - `MAX_CONCURRENT_CLIENTS`: `64` worker threads guarded by `ConnSlotGuard`
  - Provider file read caps (`providers.rs`): `1 MiB` (`/etc/hosts`), `256 KiB` (`~/.ssh/config`), `512 KiB` (`Makefile`, `package.json`, `Cargo.toml`, etc.), max `200` dynamic candidates per query
- **Wire protocol (tab-separated, single-line framing):**
  - `STATUS`, `RELOAD`, `SYNC_ENV\t<PATH>\t<FPATH>`, `SYNC_ALIASES\t<list>`
  - `SUGGEST\t<cwd>\t<buffer>`, `LIST\t<cwd>\t<buffer>`
  - `EXPLAIN\t<buffer>`, `SAFETY\t<buffer>`
  - `RAW_MENU\t<all|pipe>`, `RAW_ITEMS\t<cwd>\t<kind>\t<buffer>`, `RAW_STATE\t<cwd>\t<buffer>`
