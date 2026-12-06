use std::collections::{HashMap, HashSet};
use std::path::Path;

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ParsedContext {
    pub prefix_before_word: String,
    pub current_word: String,
    pub ends_with_space: bool,
    pub cmd: Option<String>,
    pub typed_cmd: Option<String>,
    pub args: Vec<String>,
    pub prev_token: Option<String>,
    pub used_flags: HashSet<String>,
    pub is_command_pos: bool,
}

#[derive(Debug, Clone)]
struct SpanToken {
    raw_start: usize,
    text: String,
}

fn find_active_segment_start(buf: &str) -> usize {
    let bytes = buf.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut seg_start = 0usize;
    let mut in_sq = false;
    let mut in_dq = false;
    let mut esc = false;
    let mut subst_stack: Vec<usize> = Vec::new();
    let mut paren_depth = 0usize;

    while i < n {
        let b = bytes[i];
        if esc {
            esc = false;
            i += 1;
            continue;
        }
        if in_sq {
            if b == b'\'' {
                in_sq = false;
            }
            i += 1;
            continue;
        }
        if in_dq {
            if b == b'\\' {
                esc = true;
                i += 1;
                continue;
            }
            if b == b'"' {
                in_dq = false;
                i += 1;
                continue;
            }
            if b == b'$' && i + 1 < n && bytes[i + 1] == b'(' {
                subst_stack.push(seg_start);
                paren_depth += 1;
                seg_start = i + 2;
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }

        // Unquoted
        if b == b'\\' {
            esc = true;
            i += 1;
            continue;
        }
        if b == b'\'' {
            in_sq = true;
            i += 1;
            continue;
        }
        if b == b'"' {
            in_dq = true;
            i += 1;
            continue;
        }
        if b == b'$' && i + 1 < n && bytes[i + 1] == b'(' {
            subst_stack.push(seg_start);
            paren_depth += 1;
            seg_start = i + 2;
            i += 2;
            continue;
        }
        if b == b')' && paren_depth > 0 {
            paren_depth -= 1;
            if let Some(prev) = subst_stack.pop() {
                seg_start = prev;
            }
            i += 1;
            continue;
        }
        if b == b';' || b == b'\n' || b == b'\r' {
            seg_start = i + 1;
            i += 1;
            continue;
        }
        if b == b'|' {
            if i + 1 < n && (bytes[i + 1] == b'|' || bytes[i + 1] == b'&') {
                seg_start = i + 2;
                i += 2;
            } else {
                seg_start = i + 1;
                i += 1;
            }
            continue;
        }
        if b == b'&' {
            if i + 1 < n && (bytes[i + 1] == b'&' || bytes[i + 1] == b'|') {
                seg_start = i + 2;
                i += 2;
            } else if i > 0 && (bytes[i - 1] == b'>' || bytes[i - 1] == b'<') {
                i += 1;
            } else {
                seg_start = i + 1;
                i += 1;
            }
            continue;
        }
        i += 1;
    }

    seg_start
}

fn tokenize_segment(buf: &str, seg_start: usize) -> (Vec<SpanToken>, bool) {
    let seg = &buf[seg_start..];
    let bytes = seg.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut cur_start: Option<usize> = None;
    let mut in_sq = false;
    let mut in_dq = false;
    let mut esc = false;
    let mut ends_with_space = false;

    while i < n {
        let ch = seg[i..].chars().next().unwrap();
        let ch_len = ch.len_utf8();

        if esc {
            if cur_start.is_none() {
                cur_start = Some(seg_start + i - 1);
            }
            cur.push(ch);
            esc = false;
            ends_with_space = false;
            i += ch_len;
            continue;
        }
        if in_sq {
            if cur_start.is_none() {
                cur_start = Some(seg_start + i);
            }
            if ch == '\'' {
                in_sq = false;
            } else {
                cur.push(ch);
            }
            ends_with_space = false;
            i += ch_len;
            continue;
        }
        if in_dq {
            if cur_start.is_none() {
                cur_start = Some(seg_start + i);
            }
            if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_dq = false;
            } else {
                cur.push(ch);
            }
            ends_with_space = false;
            i += ch_len;
            continue;
        }

        // Unquoted
        if ch == '\\' {
            if cur_start.is_none() {
                cur_start = Some(seg_start + i);
            }
            esc = true;
            ends_with_space = false;
            i += ch_len;
            continue;
        }
        if ch == '\'' {
            if cur_start.is_none() {
                cur_start = Some(seg_start + i);
            }
            in_sq = true;
            ends_with_space = false;
            i += ch_len;
            continue;
        }
        if ch == '"' {
            if cur_start.is_none() {
                cur_start = Some(seg_start + i);
            }
            in_dq = true;
            ends_with_space = false;
            i += ch_len;
            continue;
        }
        if ch == ' ' || ch == '\t' {
            if let Some(st) = cur_start.take() {
                tokens.push(SpanToken {
                    raw_start: st,
                    text: std::mem::take(&mut cur),
                });
            }
            ends_with_space = true;
            i += ch_len;
            continue;
        }

        if cur_start.is_none() {
            cur_start = Some(seg_start + i);
        }
        cur.push(ch);
        ends_with_space = false;
        i += ch_len;
    }

    if let Some(st) = cur_start.take() {
        tokens.push(SpanToken {
            raw_start: st,
            text: cur,
        });
    }

    (tokens, ends_with_space)
}

fn is_env_assignment(tok: &str) -> bool {
    if let Some(eq_idx) = tok.find('=') {
        if eq_idx == 0 {
            return false;
        }
        let name = tok[..eq_idx].strip_suffix('+').unwrap_or(&tok[..eq_idx]);
        let mut chars = name.chars();
        match chars.next() {
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
            _ => return false,
        }
        chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    } else {
        false
    }
}

fn is_redirection_token(tok: &str) -> bool {
    let trimmed = tok.trim_start_matches(|c: char| c.is_ascii_digit());
    trimmed.starts_with('<') || trimmed.starts_with('>')
}

fn is_noarg_wrapper(tok: &str) -> bool {
    matches!(
        tok,
        "command"
            | "builtin"
            | "exec"
            | "noglob"
            | "nocorrect"
            | "time"
            | "nohup"
            | "setsid"
            | "caffeinate"
            | "chronic"
            | "unbuffer"
            | "rlwrap"
            | "proxychains"
            | "proxychains4"
            | "!"
            | "coproc"
    )
}

fn wrapper_flag_takes_arg(wrapper: &str, flag: &str) -> bool {
    match wrapper {
        "sudo" => matches!(
            flag,
            "-u" | "-g" | "-C" | "-D" | "-h" | "-p" | "-r" | "-t" | "-T" | "-U"
        ),
        "doas" => matches!(flag, "-u" | "-C"),
        "pkexec" => flag == "--user",
        "env" => matches!(flag, "-u" | "-C" | "-S" | "-P"),
        "nice" => flag == "-n",
        "timeout" => matches!(flag, "-k" | "-s"),
        "ionice" => matches!(flag, "-c" | "-n" | "-p" | "-P" | "-u"),
        "watch" => matches!(flag, "-n" | "--interval"),
        "strace" => matches!(flag, "-e" | "-o" | "-p" | "-s" | "-u" | "-S"),
        "stdbuf" => matches!(flag, "-i" | "-o" | "-e"),
        "taskset" => matches!(flag, "-c" | "-p"),
        "chrt" => flag == "-p",
        "firejail" => matches!(flag, "--profile" | "--private" | "--net" | "--name"),
        "distrobox-enter" => matches!(flag, "-n" | "--name"),
        _ => false,
    }
}

fn canonicalize_cmd(raw: &str, aliases: Option<&HashMap<String, String>>) -> Option<String> {
    if raw.is_empty() {
        return None;
    }
    if let Some(map) = aliases {
        if let Some(target) = map.get(raw) {
            if !target.is_empty() {
                return Some(target.clone());
            }
        }
    }
    match raw {
        "ll" | "la" | "l" => return Some("ls".to_string()),
        _ => {}
    }
    if raw.contains('/') {
        if raw.starts_with('/') {
            let p = Path::new(raw);
            if p.exists() {
                if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                    return Some(name.to_string());
                }
            }
        }
        return None;
    }
    Some(raw.to_string())
}

fn collect_used_flags(args: &[String]) -> HashSet<String> {
    let mut used = HashSet::new();
    for a in args {
        if a == "-" || a == "--" {
            break;
        }
        if let Some(rest) = a.strip_prefix("--") {
            let name = rest.split('=').next().unwrap_or(rest);
            if !name.is_empty() {
                used.insert(format!("--{name}"));
            }
        } else if a.starts_with('-') && a.len() >= 2 {
            used.insert(a.clone());
        }
    }
    used
}

pub fn parse(buffer: &str) -> ParsedContext {
    parse_with_aliases(buffer, None)
}

pub fn parse_with_aliases(buffer: &str, aliases: Option<&HashMap<String, String>>) -> ParsedContext {
    let seg_start = find_active_segment_start(buffer);
    let (tokens, ends_with_space) = tokenize_segment(buffer, seg_start);

    let (completed_tokens, split_idx, current_word) = if ends_with_space || tokens.is_empty() {
        (tokens, buffer.len(), String::new())
    } else {
        let mut toks = tokens;
        let last = toks.pop().unwrap();
        let word = buffer[last.raw_start..].to_string();
        (toks, last.raw_start, word)
    };

    let prefix_before_word = buffer[..split_idx].to_string();

    // If buffer ends right after separator (like `cat a |`) with no tokens yet
    if completed_tokens.is_empty() {
        // What if `current_word` is an env assignment like `FOO=1`? Still command pos once finished.
        return ParsedContext {
            prefix_before_word,
            current_word,
            ends_with_space,
            cmd: None,
            typed_cmd: None,
            args: Vec::new(),
            prev_token: None,
            used_flags: HashSet::new(),
            is_command_pos: true,
        };
    }

    // Unwrap env assignments and command wrappers across completed_tokens
    let mut i = 0usize;
    let n = completed_tokens.len();
    let mut active_wrapper: Option<(String, Vec<String>, bool)> = None;

    while i < n {
        let tok = &completed_tokens[i].text;
        if is_redirection_token(tok) {
            i += 1;
            continue;
        }
        if is_env_assignment(tok) {
            i += 1;
            continue;
        }
        if is_noarg_wrapper(tok) {
            i += 1;
            continue;
        }
        if matches!(
            tok.as_str(),
            "sudo"
                | "doas"
                | "pkexec"
                | "env"
                | "nice"
                | "timeout"
                | "ionice"
                | "watch"
                | "strace"
                | "stdbuf"
                | "taskset"
                | "chrt"
                | "firejail"
                | "distrobox-enter"
        ) {
            let wrapper = tok.clone();
            let mut w_args = Vec::new();
            let mut expect_arg = false;
            let mut need_duration = wrapper == "timeout";
            let mut j = i + 1;
            let mut unwrapped_idx: Option<usize> = None;

            while j < n {
                let wt = &completed_tokens[j].text;
                if expect_arg {
                    w_args.push(wt.clone());
                    expect_arg = false;
                    j += 1;
                    continue;
                }
                if wt == "--" {
                    w_args.push(wt.clone());
                    j += 1;
                    if j < n {
                        unwrapped_idx = Some(j);
                    }
                    break;
                }
                if wt.starts_with('-') && wt.len() > 1 {
                    w_args.push(wt.clone());
                    if wrapper_flag_takes_arg(&wrapper, wt) {
                        expect_arg = true;
                    }
                    j += 1;
                    continue;
                }
                if (wrapper == "sudo" || wrapper == "env") && is_env_assignment(wt) {
                    w_args.push(wt.clone());
                    j += 1;
                    continue;
                }
                if need_duration {
                    w_args.push(wt.clone());
                    need_duration = false;
                    j += 1;
                    continue;
                }
                unwrapped_idx = Some(j);
                break;
            }

            if let Some(next_cmd_idx) = unwrapped_idx {
                i = next_cmd_idx;
                continue;
            } else {
                active_wrapper = Some((wrapper, w_args, expect_arg));
                i = n;
                break;
            }
        }
        break;
    }

    if let Some((wrapper, w_args, expect_arg)) = active_wrapper {
        // Still inside wrapper (e.g. `sudo -`, `sudo -u root sys`, `sudo `)
        let typing_wrapper_flag = current_word.starts_with('-') || expect_arg;
        if typing_wrapper_flag {
            let prev_token = w_args.last().cloned().or_else(|| Some(wrapper.clone()));
            let used_flags = collect_used_flags(&w_args);
            return ParsedContext {
                prefix_before_word,
                current_word,
                ends_with_space,
                cmd: Some(wrapper.clone()),
                typed_cmd: Some(wrapper),
                args: w_args,
                prev_token,
                used_flags,
                is_command_pos: false,
            };
        }
        return ParsedContext {
            prefix_before_word,
            current_word,
            ends_with_space,
            cmd: None,
            typed_cmd: None,
            args: Vec::new(),
            prev_token: None,
            used_flags: HashSet::new(),
            is_command_pos: true,
        };
    }

    if i >= n {
        // Only skipped env vars / no-arg wrappers, cursor is on command word
        return ParsedContext {
            prefix_before_word,
            current_word,
            ends_with_space,
            cmd: None,
            typed_cmd: None,
            args: Vec::new(),
            prev_token: None,
            used_flags: HashSet::new(),
            is_command_pos: true,
        };
    }

    let raw_cmd = completed_tokens[i].text.clone();
    let cmd = canonicalize_cmd(&raw_cmd, aliases);
    let args: Vec<String> = completed_tokens[i + 1..]
        .iter()
        .map(|t| t.text.clone())
        .collect();
    let prev_token = args.last().cloned();
    let used_flags = collect_used_flags(&args);

    ParsedContext {
        prefix_before_word,
        current_word,
        ends_with_space,
        cmd,
        typed_cmd: Some(raw_cmd),
        args,
        prev_token,
        used_flags,
        is_command_pos: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_command_pos_and_prefix_invariant() {
        let ctx = parse("git");
        assert!(ctx.is_command_pos);
        assert_eq!(ctx.prefix_before_word, "");
        assert_eq!(ctx.current_word, "git");
        assert_eq!(format!("{}{}", ctx.prefix_before_word, ctx.current_word), "git");
    }

    #[test]
    fn test_pipe_and_chain() {
        let ctx = parse("cat foo.txt | rg --ig");
        assert!(!ctx.is_command_pos);
        assert_eq!(ctx.cmd.as_deref(), Some("rg"));
        assert_eq!(ctx.current_word, "--ig");
        assert_eq!(ctx.prefix_before_word, "cat foo.txt | rg ");

        let ctx2 = parse("cargo build && systemc");
        assert!(ctx2.is_command_pos);
        assert_eq!(ctx2.current_word, "systemc");
        assert_eq!(ctx2.prefix_before_word, "cargo build && ");
    }

    #[test]
    fn test_sudo_unwrap_and_flag() {
        let ctx = parse("sudo -u root systemctl res");
        assert!(!ctx.is_command_pos);
        assert_eq!(ctx.cmd.as_deref(), Some("systemctl"));
        assert_eq!(ctx.current_word, "res");

        let ctx_sudo_cmd = parse("sudo sys");
        assert!(ctx_sudo_cmd.is_command_pos);
        assert_eq!(ctx_sudo_cmd.current_word, "sys");
        assert_eq!(ctx_sudo_cmd.prefix_before_word, "sudo ");

        let ctx_sudo_flag = parse("sudo -");
        assert!(!ctx_sudo_flag.is_command_pos);
        assert_eq!(ctx_sudo_flag.cmd.as_deref(), Some("sudo"));
        assert_eq!(ctx_sudo_flag.current_word, "-");
    }

    #[test]
    fn test_env_assign_and_used_flags() {
        let ctx = parse("FOO=\"a b\" curl -X ");
        assert_eq!(ctx.cmd.as_deref(), Some("curl"));
        assert!(ctx.ends_with_space);
        assert_eq!(ctx.prev_token.as_deref(), Some("-X"));
        assert_eq!(ctx.prefix_before_word, "FOO=\"a b\" curl -X ");

        let ctx2 = parse("git commit --amend -v --me");
        assert!(ctx2.used_flags.contains("--amend"));
        assert!(ctx2.used_flags.contains("-v"));
        assert_eq!(ctx2.current_word, "--me");
    }

    #[test]
    fn test_aliases_map_to_canonical() {
        let ctx = parse("ll --all");
        assert_eq!(ctx.cmd.as_deref(), Some("ls"));
        assert_eq!(ctx.current_word, "--all");
    }
}
