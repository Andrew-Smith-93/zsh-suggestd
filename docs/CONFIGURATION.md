# Configuration

`zsh-suggestd` works with zero configuration. Every knob below is optional and can be set via environment variables or the user config file.

---

## 1. Config File (`config` / `ai.conf`)

Settings and API keys can live in either:
- `${XDG_CONFIG_HOME:-$HOME/.config}/zsh-suggestd/config` (checked first)
- `${XDG_CONFIG_HOME:-$HOME/.config}/zsh-suggestd/ai.conf` (fallback)

Use simple `KEY=VALUE` lines (`#` comments and optional `export ` prefix / surrounding quotes are stripped, max 64 KiB):

```sh
mkdir -p "${XDG_CONFIG_HOME:-$HOME/.config}/zsh-suggestd"
chmod 700 "${XDG_CONFIG_HOME:-$HOME/.config}/zsh-suggestd"

cat > "${XDG_CONFIG_HOME:-$HOME/.config}/zsh-suggestd/config" <<'EOF'
# Optional AI settings
AI_PROVIDER=ollama
AI_MODEL=qwen3:8b
OLLAMA_HOST=127.0.0.1:11434

# Optional extra directories allowed for automatic --help probing
# TRUSTED_PROBE_DIRS=/opt/mytools/bin
EOF

chmod 600 "${XDG_CONFIG_HOME:-$HOME/.config}/zsh-suggestd/config"
```

Environment variables always take precedence over values in the config file.

---

## 2. Shell Integration & Keybinding Variables

Set these in `~/.zshrc` (or `~/.bashrc` / `config.fish`) **before** sourcing `zsh-suggestd`:

| Variable | Shell | Default | Purpose |
|---|---|---|---|
| `ZSH_SUGGESTD_DISABLE_KEYBINDS` | Zsh, Bash, Fish | `0` | Set to `1` to register widgets (`suggestd-fzf-pick`, `suggestd-cycle-*`) without binding default shortcuts |
| `ZSH_SUGGESTD_TUI_KEY` | Zsh | `^@` (`Ctrl+Space`) | Override key sequence bound to open the Command Builder TUI (`emacs`, `viins`, `vicmd`) |
| `ZSH_SUGGESTD_NEXT_KEY` | Zsh | `^[j` (`Alt+J`) | Override extra single-key next-cycle binding (arrow `Alt+Down` is also bound) |
| `ZSH_SUGGESTD_PREV_KEY` | Zsh | `^[k` (`Alt+K`) | Override extra single-key prev-cycle binding (arrow `Alt+Up` is also bound) |
| `ZSH_SUGGESTD_UNDO_KEY` | Zsh | `^[o` (`Alt+O`) | Override key sequence to undo an inline cycle edit |
| `ZSH_SUGGESTD_OVERRIDE_STRATEGY` | Zsh | `0` | By default, `suggestd` is prepended to `ZSH_AUTOSUGGEST_STRATEGY`. Set to `1` to replace all other strategies with `(suggestd)` |
| `ZSH_SUGGESTD_CLI_FALLBACK` | Zsh | `0` | Set to `1` to allow `suggest` subprocess fallback when the daemon socket is unavailable |

To add custom bindings manually in Zsh:

```zsh
export ZSH_SUGGESTD_DISABLE_KEYBINDS=1
eval "$(zsh-suggestd init zsh)"
bindkey '^G' suggestd-fzf-pick
```

---

## 3. Terminal Display Options

| Setting | Source | Behavior |
|---|---|---|
| `NO_COLOR` | Env (non-empty) | Disables ANSI colors in TUI frames (also `--no-color` on `zsh-suggestd tui`) |
| `CLICOLOR=0` | Env | Disables ANSI colors in TUI frames |
| `ZSH_SUGGESTD_ASCII=1` | Env (`1`/`true`/`yes`/`on`) | Uses ASCII borders (`+`, `-`, `\|`) and ASCII symbols instead of Unicode (`--ascii` flag also supported) |
| Non-UTF-8 locale or `TERM=dumb` | Env | Automatically enables ASCII mode and disables color/mouse escape sequences |

---

## 4. Indexing and `--help` Probing Controls

| Variable | Scope | Purpose |
|---|---|---|
| `ZSH_SUGGESTD_FPATH` | Daemon / TUI (`:` separated) | Extra directories containing Zsh `_cmd` completion scripts (in addition to shell startup `SYNC_ENV` `$FPATH`) |
| `ZSH_SUGGESTD_TRUSTED_PROBE_DIRS` / `TRUSTED_PROBE_DIRS` | Env or config (`:` separated) | Extra canonicalized directories allowed for automatic bounded `--help` / `-h` probing (must exist, not be a symlink, be owned by root or current UID, and not be group/world writable) |
| `ZSH_SUGGESTD_INDEX_WSL_WINDOWS` | Env (`1`) | On WSL, `/mnt/<drive>` paths are skipped during `$PATH` indexing by default to prevent NTFS I/O latency. Set to `1` to index Windows drives too |

---

## 5. AI Providers and Precedence (`Ask AI`)

`Ask AI` only sends requests when you press `Ctrl+A` (or select an AI fallback row) and submit a prompt.

### Explicit Provider Selection

Set `ZSH_SUGGESTD_AI_PROVIDER` (or `AI_PROVIDER` in config):

- `ollama` (also supports `https://...` in `OLLAMA_HOST`)
- `lmstudio` (defaults to `http://127.0.0.1:1234/v1/chat/completions`)
- `gemini` (or `google`)
- `openai` (supports `OPENAI_BASE_URL` for compatible endpoints; automatically omits `temperature` and uses `max_completion_tokens` for `o1`/`o3`/`o4` reasoning models)
- `anthropic` (or `claude`)
- `groq`
- `openrouter`
- `deepseek`
- `mistral`
- `xai` (or `grok`)
- `together`
- `github` (or `github-models`)
- `custom` (uses `ZSH_SUGGESTD_AI_URL` / `AI_URL` and optional `ZSH_SUGGESTD_AI_KEY` / `AI_API_KEY`)

### Auto-Detection Order (when `AI_PROVIDER` is unset)

1. **Local Ollama** (`OLLAMA_HOST`, default `127.0.0.1:11434`, probes `/api/tags` and skips embedding-only models)
2. **Custom URL** (`ZSH_SUGGESTD_AI_URL` / `AI_URL`)
3. **Google Gemini** (`GEMINI_API_KEY` or `GOOGLE_API_KEY`, default `gemini-2.5-flash`)
4. **OpenAI** (`OPENAI_API_KEY`, optional `OPENAI_BASE_URL`, default `gpt-4o-mini`)
5. **Anthropic Claude** (`ANTHROPIC_API_KEY`, default `claude-haiku-4-5`)
6. **Groq** (`GROQ_API_KEY`, default `llama-3.3-70b-versatile`)
7. **OpenRouter** (`OPENROUTER_API_KEY`, default `openai/gpt-4o-mini`)
8. **DeepSeek** (`DEEPSEEK_API_KEY`, default `deepseek-chat`)
9. **Mistral** (`MISTRAL_API_KEY`, default `mistral-small-latest`)
10. **xAI** (`XAI_API_KEY`, default `grok-3-mini`)
11. **Together** (`TOGETHER_API_KEY`, default `meta-llama/Llama-3.3-70B-Instruct-Turbo`)
12. **GitHub Models** (`GITHUB_MODELS_TOKEN`, default `gpt-4o-mini`)

Override the chosen model at any time with `ZSH_SUGGESTD_AI_MODEL` (or `AI_MODEL`).

---

## 6. Plugin Load Order in `.zshrc`

Place `eval "$(zsh-suggestd init zsh)"` near the **bottom** of `${ZDOTDIR:-$HOME}/.zshrc`:
- Below Powerlevel10k instant prompt
- Below Oh My Zsh and `zsh-autosuggestions` (so ZLE widget wrapping and `ZSH_AUTOSUGGEST_STRATEGY` apply cleanly)
- Below any `$PATH` / `$FPATH` / `alias` definitions you want synced into the daemon on shell startup

---

## 7. Standard Environment Paths Honored

`zsh-suggestd` automatically discovers completions, binaries, man pages, caches, and project configs from:
- `XDG_CONFIG_HOME`, `XDG_CACHE_HOME`, `XDG_DATA_HOME`, `XDG_DATA_DIRS`, `XDG_RUNTIME_DIR`
- `ZDOTDIR`, `ZSH`, `ZSH_CUSTOM` (Zsh / Oh My Zsh / user completion folders)
- `HOMEBREW_PREFIX` (and standard `/opt/homebrew` / `/usr/local` macOS Homebrew prefixes)
- `PREFIX` (Termux)
- `MANPATH`, `KUBECONFIG`
