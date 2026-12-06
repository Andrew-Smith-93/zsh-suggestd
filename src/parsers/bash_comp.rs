use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use crate::model::{sanitize_field, FlagSpec, SubcmdSpec};

const MAX_BASH_COMP_BYTES: u64 = 524_288;

fn is_valid_bash_flag(tok: &str) -> bool {
    if tok.len() < 2 || !tok.starts_with('-') || tok == "--" || tok.starts_with("---") {
        return false;
    }
    let body = tok.strip_prefix("--").unwrap_or(&tok[1..]);
    let mut chars = body.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

fn is_valid_bash_subcmd(tok: &str) -> bool {
    if tok.len() < 2 || tok.len() > 30 {
        return false;
    }
    if matches!(
        tok,
        "compgen"
            | "return"
            | "local"
            | "COMPREPLY"
            | "cur"
            | "prev"
            | "words"
            | "cword"
            | "then"
            | "else"
            | "elif"
            | "esac"
            | "done"
            | "case"
            | "true"
            | "false"
            | "auto"
            | "never"
            | "always"
            | "none"
            | "all"
    ) {
        return false;
    }
    let first = tok.bytes().next().unwrap_or(0);
    first.is_ascii_lowercase()
        && tok
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn add_flag(tok: &str, seen_flags: &mut HashSet<String>, flags: &mut Vec<FlagSpec>) {
    let clean = tok.trim_end_matches(['=', ',', ';', ')']);
    if !is_valid_bash_flag(clean) || !seen_flags.insert(clean.to_string()) {
        return;
    }
    if clean.starts_with("--") {
        flags.push(FlagSpec {
            short: None,
            long: Some(clean.to_string()),
            arg_hint: None,
            values: Vec::new(),
            desc: String::new(),
            source: "bash".to_string(),
        });
    } else if clean.len() == 2 {
        flags.push(FlagSpec {
            short: Some(clean.to_string()),
            long: None,
            arg_hint: None,
            values: Vec::new(),
            desc: String::new(),
            source: "bash".to_string(),
        });
    }
}

fn add_subcmd(tok: &str, seen_subs: &mut HashSet<String>, subcmds: &mut Vec<SubcmdSpec>) {
    if is_valid_bash_subcmd(tok) && seen_subs.insert(tok.to_string()) {
        subcmds.push(SubcmdSpec {
            name: tok.to_string(),
            desc: sanitize_field("Bash completion subcommand"),
            source: "bash".to_string(),
        });
    }
}

fn extract_quoted_words_after(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let q = bytes[i];
        if q == b'\'' || q == b'"' {
            let start = i + 1;
            let mut end = start;
            let mut esc = false;
            while end < bytes.len() {
                let b = bytes[end];
                if esc {
                    esc = false;
                } else if b == b'\\' {
                    esc = true;
                } else if b == q {
                    break;
                }
                end += 1;
            }
            if end <= bytes.len() {
                let inner = &line[start..end];
                for tok in inner.split_whitespace() {
                    if !tok.contains('$') && !tok.contains('{') && !tok.contains('`') {
                        words.push(tok.to_string());
                    }
                }
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    words
}

fn slice_for_subcmd<'a>(content: &'a str, cmd: &str, subcmds: &[&str]) -> &'a str {
    if subcmds.is_empty() {
        return content;
    }
    let joined_dash = format!("{cmd}_{}", subcmds.join("_"));
    let joined_hyphen = format!("{cmd}-{}", subcmds.join("-"));
    let last = subcmds.last().copied().unwrap_or("");
    let patterns = [
        format!("_{joined_dash}()"),
        format!("_{joined_dash} ()"),
        format!("_{joined_hyphen}()"),
        format!("__{cmd}_{last}()"),
        format!("_{cmd}_{last}()"),
        format!("_{cmd}-{last}()"),
    ];
    for pat in &patterns {
        if let Some(pos) = content.find(pat.as_str()) {
            let tail = &content[pos..];
            // Capture bounded function body (~32KB max)
            let limit = tail.len().min(32_768);
            return &tail[..limit];
        }
    }
    ""
}

pub fn parse_bash_completion_str(
    content: &str,
    cmd: &str,
    subcmds: &[&str],
) -> (Vec<SubcmdSpec>, Vec<FlagSpec>) {
    let scope = slice_for_subcmd(content, cmd, subcmds);
    if scope.is_empty() {
        return (Vec::new(), Vec::new());
    }

    let mut out_subs = Vec::new();
    let mut out_flags = Vec::new();
    let mut seen_subs = HashSet::new();
    let mut seen_flags = HashSet::new();

    for raw in scope.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        // Flag patterns inside `case` arms (`--foo|--bar)` or `-f|--file)`)
        if let Some(arm) = line.strip_suffix(')') {
            if !arm.contains('(') && !arm.contains('$') {
                for pat in arm.split('|') {
                    let p = pat.trim().trim_matches(['\'', '"']);
                    if p.starts_with('-') {
                        add_flag(p, &mut seen_flags, &mut out_flags);
                    }
                }
            }
        }

        // Static `compgen -W "..."` option/subcommand wordlists
        if let Some(pos) = line.find("compgen ") {
            let rest = &line[pos..];
            if let Some(wpos) = rest.find("-W") {
                let after_w = &rest[wpos + 2..];
                for w in extract_quoted_words_after(after_w) {
                    if w.starts_with('-') {
                        add_flag(&w, &mut seen_flags, &mut out_flags);
                    } else if subcmds.is_empty() && !line.contains("-- \"") {
                        // Only treat compgen words as subcmds when not file-arg fallback
                        if line.contains("subcommand") || line.contains("command") || line.contains("cmds") {
                            add_subcmd(&w, &mut seen_subs, &mut out_subs);
                        }
                    } else if subcmds.is_empty() && (w.chars().all(|c| c.is_ascii_lowercase() || c == '-')) {
                        // Top-level compgen wordlist with `-W 'start stop ...'`: include only if explicit cmd var absent later
                        add_subcmd(&w, &mut seen_subs, &mut out_subs);
                    }
                }
            }
        }

        // Variable assignments for options, flags, and subcommands
        if let Some((lhs, rhs)) = line.split_once('=') {
            let lhs_l = lhs.trim().trim_start_matches("local ").trim().to_ascii_lowercase();
            let rhs_t = rhs.trim();
            if rhs_t.starts_with('"') || rhs_t.starts_with('\'') || rhs_t.starts_with('(') {
                let words = if rhs_t.starts_with('(') {
                    rhs_t
                        .trim_start_matches('(')
                        .trim_end_matches(')')
                        .split_whitespace()
                        .map(|s| s.trim_matches(['\'', '"']).to_string())
                        .collect()
                } else {
                    extract_quoted_words_after(rhs_t)
                };

                if lhs_l.contains("opt") || lhs_l.contains("flag") {
                    for w in words {
                        add_flag(&w, &mut seen_flags, &mut out_flags);
                    }
                } else if subcmds.is_empty()
                    && (lhs_l == "commands"
                        || lhs_l == "subcommands"
                        || lhs_l == "cmds"
                        || lhs_l.ends_with("_commands")
                        || lhs_l.ends_with("_subcommands")
                        || lhs_l.ends_with("_cmds"))
                {
                    for w in words {
                        if w.starts_with('-') {
                            add_flag(&w, &mut seen_flags, &mut out_flags);
                        } else {
                            add_subcmd(&w, &mut seen_subs, &mut out_subs);
                        }
                    }
                }
            }
        }
    }

    (out_subs, out_flags)
}

pub fn parse_bash_completion_file(
    path: &Path,
    cmd: &str,
    subcmds: &[&str],
) -> (Vec<SubcmdSpec>, Vec<FlagSpec>) {
    let Ok(file) = File::open(path) else {
        return (Vec::new(), Vec::new());
    };
    let Ok(meta) = file.metadata() else {
        return (Vec::new(), Vec::new());
    };
    if !meta.is_file() {
        return (Vec::new(), Vec::new());
    }
    let mut buf = Vec::new();
    if file.take(MAX_BASH_COMP_BYTES).read_to_end(&mut buf).is_err() {
        return (Vec::new(), Vec::new());
    }
    let content = String::from_utf8_lossy(&buf);
    parse_bash_completion_str(&content, cmd, subcmds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bash_comp_flags_and_subcommands() {
        let sample = r#"
_mytool() {
    local commands="init build deploy"
    local opts="--help --version -v --config"
    case "$cur" in
        -o|--output)
            return 0
            ;;
        -*)
            COMPREPLY=( $(compgen -W "$opts --json" -- "$cur") )
            ;;
    esac
}
_mytool_deploy() {
    local flags="--dry-run --env -f"
    COMPREPLY=( $(compgen -W "$flags" -- "$cur") )
}
"#;
        let (sc, fl) = parse_bash_completion_str(sample, "mytool", &[]);
        assert_eq!(sc.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["init", "build", "deploy"]);
        assert!(fl.iter().any(|f| f.long.as_deref() == Some("--config")));
        assert!(fl.iter().any(|f| f.long.as_deref() == Some("--output")));
        assert!(fl.iter().any(|f| f.long.as_deref() == Some("--json")));
        assert!(fl.iter().any(|f| f.short.as_deref() == Some("-o")));

        let (_, sub_fl) = parse_bash_completion_str(sample, "mytool", &["deploy"]);
        assert!(sub_fl.iter().any(|f| f.long.as_deref() == Some("--dry-run")));
        assert!(sub_fl.iter().any(|f| f.short.as_deref() == Some("-f")));
    }
}
