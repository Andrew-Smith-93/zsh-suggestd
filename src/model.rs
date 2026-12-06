use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateKind {
    Command,
    Subcommand,
    Flag,
    Host,
    Unit,
    Target,
    Value,
}

impl CandidateKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            CandidateKind::Command => "cmd",
            CandidateKind::Subcommand => "subcmd",
            CandidateKind::Flag => "flag",
            CandidateKind::Host => "host",
            CandidateKind::Unit => "unit",
            CandidateKind::Target => "target",
            CandidateKind::Value => "value",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlagSpec {
    pub short: Option<String>,
    pub long: Option<String>,
    pub arg_hint: Option<String>,
    pub values: Vec<String>,
    pub desc: String,
    pub source: String,
}

impl FlagSpec {
    pub fn primary_insert(&self) -> Option<&str> {
        self.long.as_deref().or(self.short.as_deref())
    }

    pub fn display_label(&self) -> String {
        let mut s = match (&self.short, &self.long) {
            (Some(sh), Some(lg)) => format!("{sh}, {lg}"),
            (Some(sh), None) => sh.clone(),
            (None, Some(lg)) => lg.clone(),
            (None, None) => String::new(),
        };
        if let Some(hint) = &self.arg_hint {
            let h = hint.trim();
            if !h.is_empty() {
                s.push(' ');
                s.push_str(h);
            }
        }
        s
    }

    pub fn takes_value(&self) -> bool {
        self.arg_hint.is_some() || !self.values.is_empty()
    }

    pub fn matches_used(&self, used: &HashSet<String>) -> bool {
        if let Some(sh) = &self.short {
            if used.contains(sh) {
                return true;
            }
        }
        if let Some(lg) = &self.long {
            if used.contains(lg) {
                return true;
            }
        }
        false
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubcmdSpec {
    pub name: String,
    pub desc: String,
    pub source: String,
}

#[derive(Debug, Clone)]
pub struct CmdSpec {
    pub cmd: String,
    pub subcmd: Option<String>,
    pub subcommands: Vec<SubcmdSpec>,
    pub flags: Vec<FlagSpec>,
    pub cached_at: u64,
    pub bin_mtime: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryItem {
    pub insert: String,
    pub label: String,
    pub kind: CandidateKind,
    pub desc: String,
}

/// Return true for Unicode bidirectional override/embedding/isolate controls (Trojan Source).
pub fn is_bidi_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
    )
}

/// Strip ANSI CSI/OSC/escape sequences and optionally apply `\x08` overstrikes.
pub fn strip_ansi_escapes(input: &str, apply_backspaces: bool) -> String {
    let text = if apply_backspaces {
        let mut no_bs = Vec::with_capacity(input.len());
        for &b in input.as_bytes() {
            if b == 0x08 {
                no_bs.pop();
            } else {
                no_bs.push(b);
            }
        }
        std::borrow::Cow::Owned(String::from_utf8_lossy(&no_bs).into_owned())
    } else {
        std::borrow::Cow::Borrowed(input)
    };

    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek() {
                Some(&'[') => {
                    chars.next();
                    for nc in chars.by_ref() {
                        if ('@'..='~').contains(&nc) {
                            break;
                        }
                    }
                }
                Some(&']') => {
                    chars.next();
                    while let Some(nc) = chars.next() {
                        if nc == '\x07' {
                            break;
                        }
                        if nc == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
        } else if c == '\u{009B}' {
            // 8-bit C1 CSI introducer
            for nc in chars.by_ref() {
                if ('@'..='~').contains(&nc) {
                    break;
                }
            }
        } else if c == '\u{009D}' {
            // 8-bit C1 OSC introducer
            while let Some(nc) = chars.next() {
                if nc == '\x07' || nc == '\u{009C}' {
                    break;
                }
                if nc == '\x1b' && chars.peek() == Some(&'\\') {
                    chars.next();
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Sanitize a string for safe single-line TSV transport and disk cache.
pub fn sanitize_field(s: &str) -> String {
    let stripped = strip_ansi_escapes(s, false);
    let mut out = String::with_capacity(stripped.len().min(160));
    let mut last_space = true;
    for ch in stripped.chars() {
        if is_bidi_char(ch) {
            continue;
        }
        let c = if ch == '\t' || ch == '\r' || ch == '\n' || ch.is_control() {
            ' '
        } else {
            ch
        };
        if c == ' ' {
            if !last_space {
                out.push(' ');
                last_space = true;
            }
        } else {
            out.push(c);
            last_space = false;
        }
        if out.chars().count() >= 140 {
            break;
        }
    }
    let trimmed = out.trim();
    trimmed.to_string()
}

/// Sanitize a shell command line for `RUN`/`EDIT` TSV transport without 140-char truncation
/// or collapsing intentional spaces, while stripping ANSI escapes, line breaks, NULs, and controls.
pub fn sanitize_command_line(s: &str) -> String {
    const MAX_CMD_CHARS: usize = 16_384;
    let stripped = strip_ansi_escapes(s, false);
    let mut out = String::with_capacity(stripped.len().min(MAX_CMD_CHARS));
    let mut count = 0usize;
    for ch in stripped.chars() {
        if is_bidi_char(ch) {
            continue;
        }
        let pushed = if matches!(ch, '\t' | '\r' | '\n' | '\u{0085}' | '\u{2028}' | '\u{2029}') {
            ' '
        } else if ch.is_control() {
            continue;
        } else {
            ch
        };
        out.push(pushed);
        count += 1;
        if count >= MAX_CMD_CHARS {
            break;
        }
    }
    out.trim().to_string()
}

pub fn serialize_cmd_spec(spec: &CmdSpec) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "META\t{}\t{}\t{}\t{}\n",
        sanitize_field(&spec.cmd),
        spec.subcmd.as_deref().map(sanitize_field).unwrap_or_default(),
        spec.cached_at,
        spec.bin_mtime
    ));
    for sc in &spec.subcommands {
        out.push_str(&format!(
            "S\t{}\t{}\t{}\n",
            sanitize_field(&sc.name),
            sanitize_field(&sc.source),
            sanitize_field(&sc.desc)
        ));
    }
    for fl in &spec.flags {
        let vals = fl
            .values
            .iter()
            .map(|v| sanitize_field(v))
            .filter(|v| !v.is_empty() && !v.contains('|'))
            .collect::<Vec<_>>()
            .join("|");
        out.push_str(&format!(
            "F\t{}\t{}\t{}\t{}\t{}\t{}\n",
            fl.short.as_deref().map(sanitize_field).unwrap_or_default(),
            fl.long.as_deref().map(sanitize_field).unwrap_or_default(),
            fl.arg_hint.as_deref().map(sanitize_field).unwrap_or_default(),
            vals,
            sanitize_field(&fl.source),
            sanitize_field(&fl.desc)
        ));
    }
    out
}

pub fn deserialize_cmd_spec(text: &str) -> Option<CmdSpec> {
    let mut lines = text.lines();
    let first = lines.next()?;
    let meta: Vec<&str> = first.split('\t').collect();
    if meta.len() < 5 || meta[0] != "META" {
        return None;
    }
    let cmd = meta[1].to_string();
    let subcmd = if meta[2].is_empty() {
        None
    } else {
        Some(meta[2].to_string())
    };
    let cached_at = meta[3].parse::<u64>().ok()?;
    let bin_mtime = meta[4].parse::<u64>().ok()?;

    let mut subcommands = Vec::new();
    let mut flags = Vec::new();

    for line in lines {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.is_empty() {
            continue;
        }
        match parts[0] {
            "S" if parts.len() >= 4 => {
                subcommands.push(SubcmdSpec {
                    name: parts[1].to_string(),
                    source: parts[2].to_string(),
                    desc: parts[3].to_string(),
                });
            }
            "F" if parts.len() >= 7 => {
                let short = if parts[1].is_empty() {
                    None
                } else {
                    Some(parts[1].to_string())
                };
                let long = if parts[2].is_empty() {
                    None
                } else {
                    Some(parts[2].to_string())
                };
                let arg_hint = if parts[3].is_empty() {
                    None
                } else {
                    Some(parts[3].to_string())
                };
                let values = if parts[4].is_empty() {
                    Vec::new()
                } else {
                    parts[4]
                        .split('|')
                        .filter(|v| !v.is_empty())
                        .map(|v| v.to_string())
                        .collect()
                };
                flags.push(FlagSpec {
                    short,
                    long,
                    arg_hint,
                    values,
                    source: parts[5].to_string(),
                    desc: parts[6].to_string(),
                });
            }
            _ => {}
        }
    }

    Some(CmdSpec {
        cmd,
        subcmd,
        subcommands,
        flags,
        cached_at,
        bin_mtime,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_command_line_preserves_long_cmds_and_strips_escapes() {
        let long_cmd = format!("echo {}  two-spaces", "a".repeat(200));
        let clean = sanitize_command_line(&long_cmd);
        assert_eq!(clean, long_cmd);
        assert!(clean.len() > 140);

        let dirty = "\x1b[31mecho\x1b[0m \x1b]2;evil\x07hi\u{202E}bad\r\nnext\0";
        assert_eq!(sanitize_command_line(dirty), "echo hibad  next");
        assert_eq!(sanitize_field("\x1b[31mhello\x1b[0m\tworld"), "hello world");
    }
}
