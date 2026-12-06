use std::fs;
use std::path::Path;

use crate::model::{sanitize_field, FlagSpec, SubcmdSpec};

fn tokenize_fish_line(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut in_sq = false;
    let mut in_dq = false;
    let mut esc = false;

    for ch in line.chars() {
        if esc {
            cur.push(ch);
            esc = false;
            in_token = true;
            continue;
        }
        if in_sq {
            if ch == '\\' {
                esc = true;
            } else if ch == '\'' {
                in_sq = false;
            } else {
                cur.push(ch);
            }
            in_token = true;
            continue;
        }
        if in_dq {
            if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_dq = false;
            } else {
                cur.push(ch);
            }
            in_token = true;
            continue;
        }

        if ch == '\\' {
            esc = true;
            in_token = true;
        } else if ch == '\'' {
            in_sq = true;
            in_token = true;
        } else if ch == '"' {
            in_dq = true;
            in_token = true;
        } else if ch.is_whitespace() {
            if in_token {
                tokens.push(std::mem::take(&mut cur));
                in_token = false;
            }
        } else if ch == '#' && !in_token {
            break;
        } else {
            cur.push(ch);
            in_token = true;
        }
    }
    if in_token {
        tokens.push(cur);
    }
    tokens
}

pub fn parse_fish_completion_str(
    content: &str,
    cmd: &str,
    subcmd: Option<&str>,
) -> (Vec<SubcmdSpec>, Vec<FlagSpec>) {
    let mut subcmds = Vec::new();
    let mut flags = Vec::new();

    // Join backslash continuations
    let mut joined = Vec::new();
    let mut cur = String::new();
    for line in content.lines() {
        let t = line.trim_end_matches('\r');
        if let Some(rest) = t.trim_end().strip_suffix('\\') {
            cur.push_str(rest);
            cur.push(' ');
        } else {
            cur.push_str(t);
            joined.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        joined.push(cur);
    }

    for line in joined {
        let trimmed = line.trim();
        if !trimmed.starts_with("complete ") {
            continue;
        }
        let toks = tokenize_fish_line(trimmed);
        if toks.is_empty() || toks[0] != "complete" {
            continue;
        }

        let mut target_cmd: Option<String> = None;
        let mut short: Option<String> = None;
        let mut long: Option<String> = None;
        let mut old: Option<String> = None;
        let mut desc = String::new();
        let mut cond: Option<String> = None;
        let mut args_val: Option<String> = None;
        let mut requires_param = false;

        let mut i = 1usize;
        while i < toks.len() {
            match toks[i].as_str() {
                "-c" | "--command" => {
                    if i + 1 < toks.len() {
                        target_cmd = Some(toks[i + 1].clone());
                        i += 2;
                        continue;
                    }
                }
                "-s" | "--short-option" => {
                    if i + 1 < toks.len() && !toks[i + 1].is_empty() {
                        short = Some(format!("-{}", toks[i + 1]));
                        i += 2;
                        continue;
                    }
                }
                "-l" | "--long-option" => {
                    if i + 1 < toks.len() && !toks[i + 1].is_empty() {
                        long = Some(format!("--{}", toks[i + 1]));
                        i += 2;
                        continue;
                    }
                }
                "-o" | "--old-option" => {
                    if i + 1 < toks.len() && !toks[i + 1].is_empty() {
                        old = Some(format!("-{}", toks[i + 1]));
                        i += 2;
                        continue;
                    }
                }
                "-d" | "--description" => {
                    if i + 1 < toks.len() {
                        desc = sanitize_field(&toks[i + 1]);
                        i += 2;
                        continue;
                    }
                }
                "-n" | "--condition" => {
                    if i + 1 < toks.len() {
                        cond = Some(toks[i + 1].clone());
                        i += 2;
                        continue;
                    }
                }
                "-a" | "--arguments" => {
                    if i + 1 < toks.len() {
                        args_val = Some(toks[i + 1].clone());
                        i += 2;
                        continue;
                    }
                }
                "-r" | "--require-parameter" | "-x" | "--exclusive" => {
                    requires_param = true;
                }
                _ => {}
            }
            i += 1;
        }

        if let Some(tc) = &target_cmd {
            if tc != cmd {
                continue;
            }
        }

        // Subcommand condition filtering
        match subcmd {
            None => {
                if let Some(c) = &cond {
                    let is_top = c.contains("__fish_use_subcommand")
                        || (c.contains("not __fish_seen_subcommand_from")
                            && !c.contains("__fish_seen_subcommand_from "));
                    if !is_top {
                        continue;
                    }
                }
            }
            Some(sub) => {
                let Some(c) = &cond else {
                    continue;
                };
                if !c.split_whitespace().any(|w| w == sub) {
                    continue;
                }
            }
        }

        if short.is_none() {
            short = old;
        }

        if short.is_some() || long.is_some() {
            let mut values = Vec::new();
            if let Some(av) = &args_val {
                if !av.contains('$') && !av.contains('(') && !av.contains('{') {
                    for w in av.split_whitespace() {
                        if !w.is_empty() && w.len() <= 32 {
                            values.push(sanitize_field(w));
                        }
                    }
                }
            }
            let arg_hint = if !values.is_empty() || requires_param {
                Some("<value>".to_string())
            } else {
                None
            };
            flags.push(FlagSpec {
                short,
                long,
                arg_hint,
                values,
                desc,
                source: "fish".to_string(),
            });
        } else if subcmd.is_none() {
            if let Some(av) = &args_val {
                if !av.contains('$') && !av.contains('(') {
                    let words: Vec<&str> = av.split_whitespace().collect();
                    if words.len() == 1 {
                        let w = words[0];
                        if !w.is_empty()
                            && w.len() <= 30
                            && w.bytes().next().unwrap().is_ascii_lowercase()
                            && w.bytes()
                                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
                        {
                            subcmds.push(SubcmdSpec {
                                name: w.to_string(),
                                desc,
                                source: "fish".to_string(),
                            });
                        }
                    }
                }
            }
        }
    }

    (subcmds, flags)
}

pub fn parse_fish_completion_file(
    path: &Path,
    cmd: &str,
    subcmd: Option<&str>,
) -> (Vec<SubcmdSpec>, Vec<FlagSpec>) {
    let Ok(content) = fs::read_to_string(path) else {
        return (Vec::new(), Vec::new());
    };
    parse_fish_completion_str(&content, cmd, subcmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fish_flags_and_subcommands() {
        let sample = r#"
complete -c rg -s i -l ignore-case -d 'Searches case insensitively.'
complete -c docker -n '__fish_use_subcommand' -a 'run' -d 'Run a command in a new container'
"#;
        let (_, fl) = parse_fish_completion_str(sample, "rg", None);
        assert_eq!(fl.len(), 1);
        assert_eq!(fl[0].short.as_deref(), Some("-i"));
        assert_eq!(fl[0].long.as_deref(), Some("--ignore-case"));
        assert_eq!(fl[0].desc, "Searches case insensitively.");

        let (sc, _) = parse_fish_completion_str(sample, "docker", None);
        assert_eq!(sc.len(), 1);
        assert_eq!(sc[0].name, "run");
    }
}
