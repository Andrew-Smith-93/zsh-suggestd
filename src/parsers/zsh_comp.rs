use std::collections::HashSet;
use std::fs;

use crate::model::{sanitize_field, FlagSpec, SubcmdSpec};

fn unescape_zsh_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.peek() {
                Some(&next) if matches!(next, '\\' | ':' | '[' | ']' | '\'' | '"' | '$') => {
                    out.push(next);
                    chars.next();
                }
                _ => out.push(c),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn is_valid_flag_token(tok: &str) -> bool {
    if tok.len() < 2 || !tok.starts_with('-') {
        return false;
    }
    if tok == "--" || tok.starts_with("---") {
        return false;
    }
    let rest = if let Some(r) = tok.strip_prefix("--") {
        if r.is_empty() {
            return false;
        }
        r
    } else {
        &tok[1..]
    };
    let mut chars = rest.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn clean_flag_name(raw: &str) -> Option<(String, bool)> {
    let mut s = raw.trim();
    let mut takes_val = false;
    while let Some(last) = s.chars().last() {
        if matches!(last, '=' | '+' | '-') && s.len() > 2 {
            if matches!(last, '=' | '+') {
                takes_val = true;
            }
            s = &s[..s.len() - last.len_utf8()];
        } else {
            break;
        }
    }
    if is_valid_flag_token(s) {
        Some((s.to_string(), takes_val))
    } else {
        None
    }
}

fn extract_named_function_block(content: &str, func_names: &[&str]) -> Option<String> {
    let lines: Vec<&str> = content.lines().collect();
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        let after_or = if let Some((_, rhs)) = trimmed.split_once("||") {
            let r = rhs.trim_start();
            if r.starts_with('_') || r.starts_with("function ") {
                r
            } else {
                trimmed
            }
        } else {
            trimmed
        };
        let matched = func_names.iter().any(|name| {
            let after_opt_fn = after_or.strip_prefix("function ").unwrap_or(after_or).trim_start();
            if let Some(rest) = after_opt_fn.strip_prefix(name) {
                let r = rest.trim_start();
                r.starts_with("()") || r.starts_with('{')
            } else {
                false
            }
        });
        if matched {
            let mut block = String::new();
            let mut depth = 0i32;
            let mut opened = false;
            for &l in &lines[idx..] {
                block.push_str(l);
                block.push('\n');
                let mut in_sq = false;
                let mut in_dq = false;
                let mut esc = false;
                for ch in l.chars() {
                    if esc {
                        esc = false;
                        continue;
                    }
                    if in_sq {
                        if ch == '\'' {
                            in_sq = false;
                        }
                        continue;
                    }
                    if ch == '\\' {
                        esc = true;
                        continue;
                    }
                    if ch == '"' {
                        in_dq = !in_dq;
                        continue;
                    }
                    if ch == '\'' && !in_dq {
                        in_sq = true;
                        continue;
                    }
                    if !in_dq {
                        if ch == '{' {
                            depth += 1;
                            opened = true;
                        } else if ch == '}' {
                            depth -= 1;
                        }
                    }
                }
                if opened && depth <= 0 {
                    return Some(block);
                }
            }
            if !block.is_empty() {
                return Some(block);
            }
        }
    }
    None
}

fn count_subcmd_functions(content: &str, cmd: &str) -> usize {
    let p1 = format!("_{cmd}-");
    let p2 = format!("_{cmd}_");
    let main_fn = format!("_{cmd}");
    let mut cnt = 0usize;
    for line in content.lines() {
        let trimmed = line.trim();
        let rest = trimmed.strip_prefix("function ").unwrap_or(trimmed).trim_start();
        if (rest.starts_with(&p1) || rest.starts_with(&p2))
            && !rest.starts_with(&format!("{main_fn}()"))
            && !rest.starts_with(&format!("{main_fn} ("))
            && rest.contains('{')
        {
            cnt += 1;
        }
    }
    cnt
}

fn join_backslash_lines(text: &str) -> Vec<String> {
    let mut logical = Vec::new();
    let mut cur = String::new();
    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();
        if cur.is_empty() && trimmed.starts_with('#') {
            continue;
        }
        if let Some(without_bs) = line.trim_end().strip_suffix('\\') {
            cur.push_str(without_bs);
            cur.push(' ');
        } else {
            cur.push_str(line);
            logical.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        logical.push(cur);
    }
    logical
}

fn parse_arg_and_values(after_bracket: &str, implied_val: bool) -> (Option<String>, Vec<String>) {
    let s = after_bracket.trim_start_matches(['\'', '"', ' ', '\t']);
    if !s.starts_with(':') {
        let hint = if implied_val {
            Some("<value>".to_string())
        } else {
            None
        };
        return (hint, Vec::new());
    }
    // Skip leading "::" or ":"
    let mut rest = s.trim_start_matches(':');
    // Unwrap optional leading quote
    rest = rest.trim_start_matches(['\'', '"']);

    // First colon-separated field is description/arg_hint, second is action
    let mut arg_hint: Option<String> = None;
    let mut values: Vec<String> = Vec::new();

    // Split on unescaped ':' into parts (careful with quotes)
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut esc = false;
    for ch in rest.chars() {
        if esc {
            cur.push(ch);
            esc = false;
            continue;
        }
        if ch == '\\' {
            esc = true;
            cur.push(ch);
            continue;
        }
        if ch == ':' {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }

    if let Some(p0) = parts.first() {
        let cleaned = unescape_zsh_text(p0)
            .trim_matches(|c: char| matches!(c, '\'' | '"' | ' '))
            .to_string();
        if !cleaned.is_empty()
            && !cleaned.starts_with('_')
            && !cleaned.starts_with('(')
            && !cleaned.starts_with('$')
            && !cleaned.starts_with('{')
            && cleaned.len() <= 32
        {
            arg_hint = Some(sanitize_field(&cleaned));
        }
    }

    if let Some(p1) = parts.get(1) {
        let a = p1.trim().trim_matches(|c: char| c == '\'' || c == '"');
        if a.starts_with('(') && a.ends_with(')') && !a.contains('$') {
            let inner = a.trim_start_matches('(').trim_end_matches(')');
            if !inner.contains('$') && !inner.starts_with('_') {
                for raw_v in inner.split_whitespace() {
                    let val = raw_v
                        .split("\\:")
                        .next()
                        .unwrap_or(raw_v)
                        .split(':')
                        .next()
                        .unwrap_or(raw_v)
                        .trim_matches(|c: char| matches!(c, '\'' | '"' | '(' | ')'));
                    if !val.is_empty()
                        && !val.starts_with('$')
                        && !val.starts_with('_')
                        && val.len() <= 40
                    {
                        values.push(sanitize_field(val));
                    }
                }
            }
        }
    }

    if arg_hint.is_none() && (implied_val || !values.is_empty()) {
        arg_hint = Some("<value>".to_string());
    }
    (arg_hint, values)
}

fn quote_state_at(line: &str, upto: usize) -> (bool, bool) {
    let bytes = line.as_bytes();
    let end = upto.min(bytes.len());
    let mut in_sq = false;
    let mut in_dq = false;
    let mut esc = false;
    let mut i = 0usize;
    while i < end {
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
            } else if b == b'"' {
                in_dq = false;
            }
            i += 1;
            continue;
        }
        if b == b'\\' {
            esc = true;
        } else if b == b'\'' {
            in_sq = true;
        } else if b == b'"' {
            in_dq = true;
        }
        i += 1;
    }
    (in_sq, in_dq)
}

fn extract_flags_from_line(line: &str, out: &mut Vec<FlagSpec>) {
    // Skip Zsh parameter expansion / subscript expressions like `tmp=${words[(r)--dir[a-z]#=*]}`
    let t = line.trim();
    if t.contains("$words[") || t.contains("${words") {
        return;
    }

    let bytes = line.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;

    while i < n {
        if bytes[i] == b'#' {
            // If comment starts before any flag on line, bail
            let before = line[..i].trim();
            if before.is_empty() {
                break;
            }
        }
        if bytes[i] != b'[' {
            i += 1;
            continue;
        }
        // Check that `[` is NOT escaped
        if i > 0 && bytes[i - 1] == b'\\' {
            i += 1;
            continue;
        }

        // Look backward before `i` (skipping optional single/double quote right before `[`)
        let mut back = i;
        while back > 0 && matches!(bytes[back - 1], b'\'' | b'"') {
            back -= 1;
        }
        if back == 0 {
            i += 1;
            continue;
        }

        let mut parsed_flags: Vec<(String, bool)> = Vec::new();
        let mut is_valid_spec = false;

        if bytes[back - 1] == b'}' {
            // Brace group: find matching `{` on this line before back - 1
            if let Some(open_brace) = line[..back - 1].rfind('{') {
                let inner = &line[open_brace + 1..back - 1];
                let mut all_ok = true;
                for piece in inner.split(',') {
                    if let Some(cf) = clean_flag_name(piece) {
                        parsed_flags.push(cf);
                    } else {
                        all_ok = false;
                        break;
                    }
                }
                if all_ok && !parsed_flags.is_empty() {
                    is_valid_spec = true;
                }
            }
        } else {
            // Single option right before `back`
            let mut j = back;
            while j > 0 {
                let ch = bytes[j - 1];
                if ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_' | b'.' | b'+' | b'=') {
                    j -= 1;
                } else {
                    break;
                }
            }
            if j < back {
                // Verify left boundary is valid Zsh option spec boundary
                let boundary_ok = j == 0
                    || matches!(
                        bytes[j - 1],
                        b' ' | b'\t' | b'\'' | b'"' | b')' | b'*' | b'!' | b'}'
                    );
                if boundary_ok {
                    if let Some(cf) = clean_flag_name(&line[j..back]) {
                        parsed_flags.push(cf);
                        is_valid_spec = true;
                    }
                }
            }
        }

        if !is_valid_spec {
            i += 1;
            continue;
        }

        // Parse closing `]` of `[Description]`
        let mut k = i + 1;
        let mut desc_raw = String::new();
        let mut esc = false;
        let mut closed = false;
        while k < n {
            let ch = line[k..].chars().next().unwrap();
            let clen = ch.len_utf8();
            if esc {
                desc_raw.push('\\');
                desc_raw.push(ch);
                esc = false;
                k += clen;
                continue;
            }
            if ch == '\\' {
                esc = true;
                k += clen;
                continue;
            }
            if ch == ']' {
                closed = true;
                k += clen;
                break;
            }
            desc_raw.push(ch);
            k += clen;
        }
        if !closed {
            i += 1;
            continue;
        }

        if desc_raw == "a-z" || desc_raw == "A-Z" || desc_raw == "0-9" {
            i = k;
            continue;
        }
        let desc = sanitize_field(&unescape_zsh_text(&desc_raw));
        let implied_val = parsed_flags.iter().any(|(_, tv)| *tv);

        // Extract optional `:arg_hint:(val1 val2)` right after `]` until whitespace outside quotes.
        let mut cur_pos = k;
        let (mut in_sq, mut in_dq) = quote_state_at(line, k);
        let mut end_spec = cur_pos;
        let mut esc_after = false;
        while cur_pos < n {
            let b = bytes[cur_pos];
            if esc_after {
                esc_after = false;
                cur_pos += 1;
                end_spec = cur_pos;
                continue;
            }
            if b == b'\\' && !in_sq {
                esc_after = true;
                cur_pos += 1;
                end_spec = cur_pos;
                continue;
            }
            if b == b'\'' && !in_dq {
                in_sq = !in_sq;
                cur_pos += 1;
                end_spec = cur_pos;
                continue;
            }
            if b == b'"' && !in_sq {
                in_dq = !in_dq;
                cur_pos += 1;
                end_spec = cur_pos;
                continue;
            }
            if !in_sq && !in_dq && (b == b' ' || b == b'\t') {
                break;
            }
            cur_pos += 1;
            end_spec = cur_pos;
        }
        let after_bracket = &line[k..end_spec];
        let (arg_hint, values) = parse_arg_and_values(after_bracket, implied_val);

        let mut short = None;
        let mut long = None;
        for (fl, _) in parsed_flags {
            if fl.starts_with("--") {
                if long.is_none() {
                    long = Some(fl);
                }
            } else if short.is_none() {
                short = Some(fl);
            }
        }
        if short.is_some() || long.is_some() {
            out.push(FlagSpec {
                short,
                long,
                arg_hint,
                values,
                desc,
                source: "zsh".to_string(),
            });
        }
        i = end_spec;
    }
}

fn extract_subcommands_from_lines(lines: &[String], subcmds: &mut Vec<SubcmdSpec>) {
    let mut seen: HashSet<String> = HashSet::new();
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        // Only consider explicit quoted `'subcmd:Description'` or `"subcmd:Description"` array lines
        // that aren't option flag definitions
        if trimmed.starts_with("'-")
            || trimmed.starts_with("\"-")
            || trimmed.starts_with("'{")
            || trimmed.starts_with('{')
            || trimmed.starts_with('(')
        {
            continue;
        }
        // Scan quoted strings on the line
        let bytes = trimmed.as_bytes();
        let n = bytes.len();
        let mut i = 0usize;
        while i < n {
            let q = bytes[i];
            if q != b'\'' && q != b'"' {
                i += 1;
                continue;
            }
            let start = i + 1;
            let mut end = start;
            let mut esc = false;
            let mut closed = false;
            while end < n {
                let b = bytes[end];
                if esc {
                    esc = false;
                    end += 1;
                    continue;
                }
                if b == b'\\' {
                    esc = true;
                    end += 1;
                    continue;
                }
                if b == q {
                    closed = true;
                    break;
                }
                end += 1;
            }
            if !closed {
                break;
            }
            let item = &trimmed[start..end];
            i = end + 1;

            if let Some((left, right)) = item.split_once(':') {
                // Subcommand name must be strict lowercase identifier (never empty, no flags/paths/vars)
                if left.len() < 2
                    || left.len() > 30
                    || !left.bytes().next().unwrap().is_ascii_lowercase()
                    || !left
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
                {
                    continue;
                }
                let rtrim = right.trim();
                if rtrim.is_empty()
                    || rtrim.starts_with(':')
                    || rtrim.starts_with('_')
                    || rtrim.starts_with('$')
                    || rtrim.starts_with('(')
                    || rtrim.starts_with('{')
                    || rtrim.starts_with('/')
                    || rtrim.starts_with('|')
                    || rtrim.contains(":_")
                    || rtrim.contains(":(")
                    || rtrim.contains(":{")
                    || rtrim.contains("source:")
                {
                    continue;
                }
                // Filter common false-positives from key=val or git completion tags
                if matches!(
                    left,
                    "true" | "false" | "auto" | "never" | "always" | "yes" | "no" | "none" | "all"
                ) {
                    continue;
                }
                let desc = sanitize_field(&unescape_zsh_text(rtrim));
                if !desc.is_empty() && seen.insert(left.to_string()) {
                    subcmds.push(SubcmdSpec {
                        name: left.to_string(),
                        desc,
                        source: "zsh".to_string(),
                    });
                }
            }
        }
    }
}

fn extract_subcmd_function_block_chain(content: &str, cmd: &str, subcmds: &[&str]) -> Option<String> {
    if subcmds.is_empty() {
        return None;
    }
    let joined_hyphen = subcmds.join("-");
    let joined_under = subcmds.join("_");
    let cands = [
        format!("_{cmd}-{joined_hyphen}"),
        format!("_{cmd}_{joined_under}"),
        format!("_{cmd}__{joined_under}"),
        format!("_{cmd}-{joined_under}"),
        format!("_{cmd}_{joined_hyphen}"),
    ];
    let refs: Vec<&str> = cands.iter().map(String::as_str).collect();
    if let Some(block) = extract_named_function_block(content, &refs) {
        return Some(block);
    }
    if subcmds.len() > 1 {
        if let Some(&last) = subcmds.last() {
            let l1 = format!("_{cmd}-{last}");
            let l2 = format!("_{cmd}_{last}");
            let l3 = format!("_{cmd}__{last}");
            return extract_named_function_block(content, &[&l1, &l2, &l3]);
        }
    }
    None
}

fn extract_inline_describe_subcommands(lines: &[String], subcmds: &mut Vec<SubcmdSpec>) {
    let mut sub_lines = Vec::new();
    let mut in_cmd_block = false;
    let mut depth = 0i32;

    for raw in lines {
        let t = raw.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let lower = t.to_ascii_lowercase();
        if !in_cmd_block {
            if ((lower.contains("commands=(") || lower.contains("subcommands=(") || lower.contains("cmds=("))
                && !t.starts_with("'-")
                && !t.starts_with("\"-")
                && !t.starts_with("--")
                && !t.starts_with("'{"))
                || lower.starts_with("_describe ") && (lower.contains("command") || lower.contains("subcommand"))
            {
                in_cmd_block = true;
                depth = t.matches('(').count() as i32 - t.matches(')').count() as i32;
                sub_lines.push(raw.clone());
                if depth <= 0 && !t.ends_with('(') {
                    in_cmd_block = false;
                }
            }
        } else {
            depth += t.matches('(').count() as i32;
            depth -= t.matches(')').count() as i32;
            sub_lines.push(raw.clone());
            if depth <= 0 {
                in_cmd_block = false;
            }
        }
    }
    if !sub_lines.is_empty() {
        extract_subcommands_from_lines(&sub_lines, subcmds);
    }
}

#[allow(dead_code)]
pub fn parse_zsh_completion_files(
    paths: &[std::path::PathBuf],
    cmd: &str,
    subcmd: Option<&str>,
) -> (Vec<SubcmdSpec>, Vec<FlagSpec>) {
    match subcmd {
        Some(s) => parse_zsh_completion_files_chain(paths, cmd, &[s]),
        None => parse_zsh_completion_files_chain(paths, cmd, &[]),
    }
}

pub fn parse_zsh_completion_files_chain(
    paths: &[std::path::PathBuf],
    cmd: &str,
    subcmds_chain: &[&str],
) -> (Vec<SubcmdSpec>, Vec<FlagSpec>) {
    let mut subcmds = Vec::new();
    let mut flags = Vec::new();

    for path in paths {
        let Ok(content) = fs::read_to_string(path) else {
            continue;
        };

        if !subcmds_chain.is_empty() {
            let Some(block) = extract_subcmd_function_block_chain(&content, cmd, subcmds_chain) else {
                continue;
            };
            let logical = join_backslash_lines(&block);
            for line in &logical {
                extract_flags_from_line(line, &mut flags);
            }
            extract_inline_describe_subcommands(&logical, &mut subcmds);
        } else {
            let main_fn = format!("_{cmd}");
            let scoped_flags = if count_subcmd_functions(&content, cmd) >= 3 {
                extract_named_function_block(&content, &[&main_fn])
            } else {
                None
            };

            let flag_text = scoped_flags.as_deref().unwrap_or(&content);
            let flag_lines = join_backslash_lines(flag_text);
            for line in &flag_lines {
                extract_flags_from_line(line, &mut flags);
            }

            let cmds_fn = format!("_{cmd}_commands");
            if let Some(sub_text) = extract_named_function_block(&content, &[&cmds_fn]) {
                let sub_lines = join_backslash_lines(&sub_text);
                extract_subcommands_from_lines(&sub_lines, &mut subcmds);
            }
            if subcmds.is_empty() {
                if let Some(main_block) = scoped_flags.or_else(|| extract_named_function_block(&content, &[&main_fn])) {
                    let main_lines = join_backslash_lines(&main_block);
                    extract_inline_describe_subcommands(&main_lines, &mut subcmds);
                }
            }
        }

        if !flags.is_empty() || !subcmds.is_empty() {
            break;
        }
    }

    (subcmds, flags)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_curl_and_fd_zsh_flags() {
        let sample = r#"
_arguments -C -S \
  {-X,--request}'[Specify request method to use]':'<method>':'(DELETE GET HEAD POST PUT)' \
  --ssl-sessions'[Load/save SSL session tickets from/to this file]':'<filename>':_files \
  $no'(no-ignore-partial)*'{-u,--unrestricted}'[alias for --no-ignore]' \
  '(-d --max-depth)'{-d+,--max-depth=}'[set max directory depth]:depth' \
  '(--no-ignore-vcs)--ignore-vcs[Ignore VCS]'
"#;
        let lines = join_backslash_lines(sample);
        let mut flags = Vec::new();
        for l in &lines {
            extract_flags_from_line(l, &mut flags);
        }
        assert_eq!(flags.len(), 5);
        assert_eq!(flags[0].short.as_deref(), Some("-X"));
        assert_eq!(flags[0].long.as_deref(), Some("--request"));
        assert_eq!(flags[0].arg_hint.as_deref(), Some("<method>"));
        assert_eq!(flags[0].values, vec!["DELETE", "GET", "HEAD", "POST", "PUT"]);

        assert_eq!(flags[1].long.as_deref(), Some("--ssl-sessions"));
        assert_eq!(flags[2].short.as_deref(), Some("-u"));
        assert_eq!(flags[2].long.as_deref(), Some("--unrestricted"));
        assert_eq!(flags[3].short.as_deref(), Some("-d"));
        assert_eq!(flags[3].long.as_deref(), Some("--max-depth"));
        assert_eq!(flags[3].arg_hint.as_deref(), Some("depth"));
        assert_eq!(flags[4].long.as_deref(), Some("--ignore-vcs"));
    }

    #[test]
    fn test_systemctl_subcommands() {
        let sample = r#"
    local -a unit_commands=(
        "start:Start (activate) one or more units"
        "restart:Start or restart one or more units"
    )
"#;
        let lines = join_backslash_lines(sample);
        let mut subcmds = Vec::new();
        extract_subcommands_from_lines(&lines, &mut subcmds);
        assert_eq!(subcmds.len(), 2);
        assert_eq!(subcmds[0].name, "start");
        assert_eq!(subcmds[1].name, "restart");
    }

    #[test]
    fn test_nested_subcommand_and_inline_describe() {
        let sample = r#"
_demo() {
  local -a commands=(
    "compose:Docker Compose"
  )
  _describe 'command' commands
}
_demo_compose() {
  local -a subcommands=(
    "up:Create and start containers"
    "down:Stop and remove containers"
  )
  _arguments '--project-name=[Specify project name]:name'
}
_demo_compose_up() {
  _arguments \
    {-d,--detach}'[Detached mode: Run containers in the background]' \
    '--build[Build images before starting containers]'
}
"#;
        let uniq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("zsh_comp_nested_{uniq}.zsh"));
        fs::write(&path, sample).unwrap();

        let (top_subs, _) = parse_zsh_completion_files_chain(std::slice::from_ref(&path), "demo", &[]);
        assert_eq!(top_subs.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["compose"]);

        let (c_subs, c_flags) = parse_zsh_completion_files_chain(std::slice::from_ref(&path), "demo", &["compose"]);
        assert!(c_subs.iter().any(|s| s.name == "up"));
        assert!(c_subs.iter().any(|s| s.name == "down"));
        assert!(c_flags.iter().any(|f| f.long.as_deref() == Some("--project-name")));

        let (_, up_flags) = parse_zsh_completion_files_chain(std::slice::from_ref(&path), "demo", &["compose", "up"]);
        assert!(up_flags.iter().any(|f| f.short.as_deref() == Some("-d") && f.long.as_deref() == Some("--detach")));
        assert!(up_flags.iter().any(|f| f.long.as_deref() == Some("--build")));

        let _ = fs::remove_file(&path);
    }
}
