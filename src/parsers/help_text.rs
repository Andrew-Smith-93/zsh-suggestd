use std::fs;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::model::{sanitize_field, strip_ansi_escapes, FlagSpec, SubcmdSpec};
use crate::server::current_uid;

const NEVER_EXEC: &[&str] = &[
    "rm", "rmdir", "mv", "cp", "dd", "shred", "mkfs", "fdisk", "gdisk", "parted", "wipefs",
    "blkdiscard", "mkswap", "swapon", "swapoff", "cryptsetup", "dmsetup", "badblocks", "lvremove",
    "vgremove", "pvremove", "zpool", "zfs", "mount", "umount", "reboot", "poweroff", "shutdown",
    "halt", "init", "telinit", "kexec", "kill", "killall", "pkill", "su", "sudo", "doas",
    "passwd", "chpasswd", "useradd", "userdel", "usermod", "chmod", "chown", "chgrp", "crontab",
    "at", "wall", "write", "mail", "sendmail", "insmod", "rmmod", "service", "ssh", "scp", "sftp",
    "telnet", "nc", "netcat", "socat", "vi", "vim", "nvim", "nano", "ed", "emacs", "less", "more",
    "cat", "tac", "tee", "yes", "true", "false", "sleep", "watch", "top", "htop", "btop", "clear",
    "reset", "exit", "logout", "exec", "eval", "source", "bash", "zsh", "sh", "fish", "dash",
    "csh", "tcsh", "login", "screen", "tmux", "foot", "footclient", "kitty", "alacritty",
    "wezterm", "firefox", "firefox-esr", "code", "Hyprland", "hyprland", "spotify", "discord",
    "steam", "wl-copy", "wl-paste", "xclip", "xsel", "pbcopy", "pbpaste", "grim", "slurp",
    "open", "xdg-open", "osascript", "zenity", "kdialog", "notify-send", "dconf", "gsettings",
    "xargs", "nohup", "setsid",
];

const ROOT_TRUSTED_DIRS: &[&str] = &["/usr/bin/", "/bin/", "/usr/sbin/", "/sbin/"];

const PKG_TRUSTED_DIRS: &[&str] = &[
    "/usr/local/bin/",
    "/usr/local/sbin/",
    "/opt/homebrew/bin/",
    "/opt/homebrew/sbin/",
    "/home/linuxbrew/.linuxbrew/bin/",
    "/home/linuxbrew/.linuxbrew/sbin/",
    "/opt/local/bin/",
    "/opt/local/sbin/",
    "/run/current-system/sw/bin/",
    "/etc/profiles/per-user/",
    "/snap/bin/",
    "/var/lib/flatpak/exports/bin/",
    "/nix/store/",
    "/nix/var/nix/profiles/",
];

fn opt_in_trusted_probe_dirs() -> Vec<String> {
    let mut out = Vec::new();
    let env_val = std::env::var("ZSH_SUGGESTD_TRUSTED_PROBE_DIRS").ok();
    let cfg_val = crate::tui::ai::load_config_map()
        .get("TRUSTED_PROBE_DIRS")
        .cloned();
    for src in [env_val, cfg_val].into_iter().flatten() {
        for raw in src.split(':') {
            let trimmed = raw.trim().trim_end_matches('/');
            if trimmed.is_empty() || !Path::new(trimmed).is_absolute() {
                continue;
            }
            if let Ok(canon) = fs::canonicalize(trimmed) {
                if let Ok(meta) = fs::symlink_metadata(&canon) {
                    if meta.is_dir() && (meta.mode() & 0o022) == 0 {
                        let uid = current_uid();
                        if meta.uid() == 0 || meta.uid() == uid {
                            let mut s = canon.to_string_lossy().to_string();
                            if !s.ends_with('/') {
                                s.push('/');
                            }
                            out.push(s);
                        }
                    }
                }
            }
        }
    }
    out
}

pub fn is_safe_to_probe(cmd: &str, bin_path: Option<&Path>) -> bool {
    if cmd.is_empty()
        || cmd.starts_with('-')
        || cmd.chars().any(char::is_control)
        || NEVER_EXEC.contains(&cmd)
        || cmd.starts_with("mkfs.")
    {
        return false;
    }
    let Some(p) = bin_path else {
        return false;
    };
    if !p.is_absolute() {
        return false;
    }
    let Ok(canon) = fs::canonicalize(p) else {
        return false;
    };
    let s = canon.to_string_lossy();
    let in_root_dir = ROOT_TRUSTED_DIRS.iter().any(|d| s.starts_with(d));
    let in_pkg_dir = PKG_TRUSTED_DIRS.iter().any(|d| s.starts_with(d));
    let in_opt_dir = opt_in_trusted_probe_dirs()
        .iter()
        .any(|d| s.starts_with(d.as_str()));
    if !in_root_dir && !in_pkg_dir && !in_opt_dir {
        return false;
    }

    let Ok(meta) = fs::metadata(&canon) else {
        return false;
    };
    if !meta.is_file() || (meta.mode() & 0o022) != 0 {
        return false;
    }
    let uid = current_uid();
    let owner_ok = if in_root_dir {
        meta.uid() == 0
    } else {
        meta.uid() == 0 || meta.uid() == uid
    };
    if !owner_ok {
        return false;
    }
    if let Some(parent) = canon.parent() {
        if let Ok(pmeta) = fs::symlink_metadata(parent) {
            if (pmeta.mode() & 0o022) != 0 {
                return false;
            }
        }
    }
    true
}

pub fn strip_ansi_and_overstrikes(input: &str) -> String {
    strip_ansi_escapes(input, true)
}

fn read_capped<R: Read>(mut reader: R, max_bytes: usize) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    while buf.len() < max_bytes {
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let take = n.min(max_bytes - buf.len());
                buf.extend_from_slice(&chunk[..take]);
            }
        }
    }
    buf
}

pub fn run_cmd_bounded(
    bin: &Path,
    args: &[&str],
    extra_env: &[(&str, &str)],
    timeout_ms: u64,
    max_bytes: usize,
) -> Option<String> {
    let mut command = Command::new(bin);
    command
        .args(args)
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("PAGER", "cat")
        .env("MANPAGER", "cat")
        .env("GIT_PAGER", "cat")
        .env("NO_COLOR", "1")
        .env("TERM", "dumb")
        .env("COLUMNS", "120")
        .env("LC_ALL", "C");
    for env_key in [
        "LD_PRELOAD",
        "LD_LIBRARY_PATH",
        "LD_AUDIT",
        "DYLD_INSERT_LIBRARIES",
        "DYLD_LIBRARY_PATH",
        "DYLD_FRAMEWORK_PATH",
        "BASH_ENV",
        "ENV",
        "CDPATH",
        "IFS",
        "PERL5OPT",
        "PERL5LIB",
        "PYTHONINSPECT",
        "PYTHONSTARTUP",
        "PYTHONPATH",
        "RUBYOPT",
        "NODE_OPTIONS",
        "GIT_EXEC_PATH",
    ] {
        command.env_remove(env_key);
    }
    for (k, v) in extra_env {
        command.env(k, v);
    }

    let mut child = command.spawn().ok()?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let h_out = stdout.map(|s| thread::spawn(move || read_capped(s, max_bytes)));
    let h_err = stderr.map(|s| thread::spawn(move || read_capped(s, max_bytes)));

    let start = Instant::now();
    let limit = Duration::from_millis(timeout_ms);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if start.elapsed() >= limit {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                let _ = child.kill();
                break;
            }
        }
    }

    let out_bytes = h_out.and_then(|h| h.join().ok()).unwrap_or_default();
    let err_bytes = h_err.and_then(|h| h.join().ok()).unwrap_or_default();

    let combined = if out_bytes.len() >= err_bytes.len() {
        out_bytes
    } else {
        err_bytes
    };
    if combined.is_empty() {
        return None;
    }
    Some(strip_ansi_and_overstrikes(&String::from_utf8_lossy(
        &combined,
    )))
}

fn is_valid_flag_name(tok: &str) -> bool {
    if tok.len() < 2 || !tok.starts_with('-') || tok == "--" || tok.starts_with("---") {
        return false;
    }
    let body = tok.strip_prefix("--").unwrap_or(&tok[1..]);
    if body.is_empty() {
        return false;
    }
    let mut chars = body.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn parse_option_names_chunk(chunk: &str) -> (Option<String>, Option<String>, Vec<String>, Option<String>) {
    let mut short: Option<String> = None;
    let mut longs: Vec<String> = Vec::new();
    let mut arg_hint: Option<String> = None;

    for raw_part in chunk.split(',') {
        let part = raw_part.trim();
        if !part.starts_with('-') {
            continue;
        }
        // Separate leading option name from optional `=<ARG>`, `[=<ARG>]`, or ` <ARG>`
        // (Preserve `--[no-]flag` brackets inside option names)
        let scan_from = if part.starts_with("--[no-]") {
            "--[no-]".len()
        } else {
            0
        };
        let mut split_at = part.len();
        for (idx, ch) in part[scan_from..].char_indices() {
            if matches!(ch, ' ' | '\t' | '=' | '[' | '<') {
                split_at = scan_from + idx;
                break;
            }
        }
        let flag_raw = part[..split_at].trim_end_matches("...");
        let hint_part = part[split_at..].trim_start_matches(['=', ' ', '\t']);
        if arg_hint.is_none() && !hint_part.is_empty() && hint_part.len() <= 32 {
            arg_hint = Some(sanitize_field(hint_part));
        }

        if let Some(rest) = flag_raw.strip_prefix("--[no-]") {
            let clean = rest.trim_end_matches(['.', ',']);
            if !clean.is_empty() {
                let pos = format!("--{clean}");
                let neg = format!("--no-{clean}");
                if is_valid_flag_name(&pos) {
                    longs.push(pos);
                }
                if is_valid_flag_name(&neg) {
                    longs.push(neg);
                }
            }
        } else if is_valid_flag_name(flag_raw) {
            if flag_raw.starts_with("--") {
                longs.push(flag_raw.to_string());
            } else if short.is_none() {
                short = Some(flag_raw.to_string());
            }
        }
    }

    let primary_long = longs.first().cloned();
    let extra_longs = if longs.len() > 1 {
        longs[1..].to_vec()
    } else {
        Vec::new()
    };
    (short, primary_long, extra_longs, arg_hint)
}

fn find_flag_desc_split(trimmed_line: &str) -> (&str, &str) {
    let bytes = trimmed_line.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut in_angle = 0i32;
    let mut in_bracket = 0i32;
    let mut in_paren = 0i32;

    while i < n {
        let b = bytes[i];
        match b {
            b'<' => in_angle += 1,
            b'>' if in_angle > 0 => in_angle -= 1,
            b'[' => in_bracket += 1,
            b']' if in_bracket > 0 => in_bracket -= 1,
            b'(' => in_paren += 1,
            b')' if in_paren > 0 => in_paren -= 1,
            b':' if in_angle == 0 && in_bracket == 0 && in_paren == 0 => {
                // Fastfetch style: `  -h, --help <?command>: Display ...`
                if i + 1 < n && bytes[i + 1] == b' ' {
                    return (&trimmed_line[..i], trimmed_line[i + 1..].trim());
                }
            }
            b' ' | b'\t' if in_angle == 0 && in_bracket == 0 && in_paren == 0 => {
                // 2+ spaces separator
                if i + 1 < n && (bytes[i + 1] == b' ' || bytes[i + 1] == b'\t') {
                    return (trimmed_line[..i].trim(), trimmed_line[i..].trim());
                }
                // ` --long - Description`
                if i + 2 < n && bytes[i + 1] == b'-' && bytes[i + 2] == b' ' {
                    return (trimmed_line[..i].trim(), trimmed_line[i + 2..].trim());
                }
            }
            _ => {}
        }
        i += 1;
    }
    (trimmed_line, "")
}

fn extract_possible_values(text: &str) -> Vec<String> {
    let lower = text.to_ascii_lowercase();
    if let Some(pos) = lower.find("[possible values:") {
        let rest = &text[pos + "[possible values:".len()..];
        if let Some(end) = rest.find(']') {
            return rest[..end]
                .split(',')
                .map(sanitize_field)
                .filter(|v| !v.is_empty() && !v.contains(' ') && v.len() <= 32)
                .collect();
        }
    }
    Vec::new()
}

fn visual_indent(line: &str) -> usize {
    let mut n = 0usize;
    for b in line.bytes() {
        match b {
            b' ' => n += 1,
            b'\t' => n += 4,
            _ => break,
        }
    }
    n
}

fn is_cmd_section_header(trimmed: &str) -> bool {
    let lower = trimmed.to_ascii_lowercase();
    let exactish = [
        "commands:",
        "subcommands:",
        "available commands:",
        "management commands:",
        "installed commands:",
        "most used commands:",
        "basic commands:",
        "common commands:",
        "swarm commands:",
        "unit commands:",
        "unit file commands:",
        "machine commands:",
        "plumbing commands:",
        "the commands are:",
        "all commands:",
        "subgroups:",
        "core commands:",
        "general commands:",
        "additional commands:",
        "actions:",
        "operations:",
        "positional arguments:",
        "command",
        "commands",
    ];
    if exactish.contains(&lower.as_str()) {
        return true;
    }
    if lower.ends_with(" commands:")
        || lower.starts_with("management commands")
        || lower.ends_with(" subgroups:")
    {
        return true;
    }
    // git help groups
    matches!(
        lower.as_str(),
        "start a working area (see also: git help tutorial)"
            | "work on the current change (see also: git help everyday)"
            | "examine the history and state (see also: git help revisions)"
            | "grow, mark and tweak your common history"
            | "collaborate (see also: git help workflows)"
    )
}

fn is_non_cmd_header(trimmed: &str) -> bool {
    let lower = trimmed.to_ascii_lowercase();
    (lower.ends_with(':') && !is_cmd_section_header(trimmed))
        || lower.starts_with("run '")
        || lower.starts_with("usage:")
}

fn try_parse_argparse_choices(trimmed: &str) -> Vec<SubcmdSpec> {
    let Some(rest) = trimmed.strip_prefix('{') else {
        return Vec::new();
    };
    let Some(close) = rest.find('}') else {
        return Vec::new();
    };
    let inner = &rest[..close];
    if !inner.contains(',') {
        return Vec::new();
    }
    let mut out = Vec::new();
    for raw in inner.split(',') {
        let name = raw.trim();
        if !name.is_empty()
            && name.len() <= 30
            && name.bytes().next().unwrap().is_ascii_lowercase()
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        {
            out.push(SubcmdSpec {
                name: name.to_string(),
                desc: "Subcommand".to_string(),
                source: "help".to_string(),
            });
        }
    }
    out
}

fn try_parse_subcmd_line(trimmed: &str) -> Option<(String, String)> {
    if trimmed.starts_with('-') || trimmed.starts_with('<') || trimmed.starts_with('[') {
        return None;
    }
    let (name_raw, desc_raw) = if let Some((l, r)) = trimmed.split_once('→') {
        (l.split_whitespace().next()?, r.trim())
    } else if let Some((l, r)) = trimmed.split_once(" - ") {
        (l.split_whitespace().next()?, r.trim())
    } else {
        // Check first token followed by 2+ spaces
        let mut ws_start = None;
        for (idx, ch) in trimmed.char_indices() {
            if ch.is_whitespace() {
                ws_start = Some(idx);
                break;
            }
        }
        let idx = ws_start?;
        let left = &trimmed[..idx];
        let after = &trimmed[idx..];
        let spaces = after.chars().take_while(|c| *c == ' ').count();
        if spaces < 2 {
            return None;
        }
        (left, after.trim())
    };

    let name = name_raw.trim_end_matches('*').trim_end_matches(',');
    if name.is_empty()
        || name.len() > 30
        || !name.bytes().next().unwrap().is_ascii_lowercase()
        || !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    {
        return None;
    }
    if desc_raw.is_empty() {
        return None;
    }
    Some((name.to_string(), sanitize_field(desc_raw)))
}

pub fn parse_help_output(text: &str) -> (Vec<SubcmdSpec>, Vec<FlagSpec>) {
    let lines: Vec<&str> = text.lines().collect();
    let mut subcmds = Vec::new();
    let mut flags: Vec<FlagSpec> = Vec::new();

    let mut in_cmd_section = false;
    let mut i = 0usize;

    while i < lines.len() {
        let raw = lines[i];
        let indent = visual_indent(raw);
        let trimmed = raw.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Section tracking for subcommands
        if indent <= 2 && is_cmd_section_header(trimmed) {
            in_cmd_section = true;
            i += 1;
            continue;
        }
        if indent == 0 && is_non_cmd_header(trimmed) {
            in_cmd_section = false;
        }

        // Option detection: indented 1..=12 columns, starts with `-` followed by alnum or `-`
        if (1..=12).contains(&indent) && trimmed.starts_with('-') {
            let after_dash = trimmed.chars().nth(1);
            if after_dash
                .map(|c| c.is_ascii_alphanumeric() || c == '-')
                .unwrap_or(false)
            {
                let (opts_chunk, same_line_desc) = find_flag_desc_split(trimmed);
                let (short, primary_long, extra_longs, arg_hint) =
                    parse_option_names_chunk(opts_chunk);
                if short.is_some() || primary_long.is_some() {
                    let mut desc = sanitize_field(same_line_desc);
                    let mut values = extract_possible_values(same_line_desc);

                    // Collect continuation / Clap 2-line description from following more-indented lines
                    let mut j = i + 1;
                    let mut cont_text = String::new();
                    while j < lines.len() {
                        let next_raw = lines[j];
                        let next_trim = next_raw.trim();
                        if next_trim.is_empty() {
                            break;
                        }
                        let next_indent = visual_indent(next_raw);
                        if next_indent <= indent || next_trim.starts_with('-') {
                            break;
                        }
                        // Only take deeply indented continuation lines (>= indent + 4 or >= 10)
                        if next_indent < indent + 4 && next_indent < 10 {
                            break;
                        }
                        if !cont_text.is_empty() {
                            cont_text.push(' ');
                        }
                        cont_text.push_str(next_trim);
                        j += 1;
                    }

                    if !cont_text.is_empty() {
                        if values.is_empty() {
                            values = extract_possible_values(&cont_text);
                        }
                        let cleaned_cont = sanitize_field(&cont_text);
                        if desc.is_empty() {
                            desc = cleaned_cont;
                        } else if desc.len() < 75 {
                            desc = sanitize_field(&format!("{desc} {cleaned_cont}"));
                        }
                    }

                    flags.push(FlagSpec {
                        short,
                        long: primary_long,
                        arg_hint: arg_hint.clone(),
                        values: values.clone(),
                        desc: desc.clone(),
                        source: "help".to_string(),
                    });
                    for extra in extra_longs {
                        flags.push(FlagSpec {
                            short: None,
                            long: Some(extra),
                            arg_hint: arg_hint.clone(),
                            values: values.clone(),
                            desc: desc.clone(),
                            source: "help".to_string(),
                        });
                    }
                    i = j;
                    continue;
                }
            }
        }

        // Subcommand detection inside command section
        if in_cmd_section && (1..=8).contains(&indent) {
            for ap in try_parse_argparse_choices(trimmed) {
                if !subcmds.iter().any(|s: &SubcmdSpec| s.name == ap.name) {
                    subcmds.push(ap);
                }
            }
            if let Some((name, desc)) = try_parse_subcmd_line(trimmed) {
                if !subcmds.iter().any(|s: &SubcmdSpec| s.name == name) {
                    subcmds.push(SubcmdSpec {
                        name,
                        desc,
                        source: "help".to_string(),
                    });
                }
            }
        }

        i += 1;
    }

    (subcmds, flags)
}

#[allow(dead_code)]
pub fn probe_help(
    cmd: &str,
    subcmd: Option<&str>,
    bin_path: Option<&Path>,
) -> (Vec<SubcmdSpec>, Vec<FlagSpec>) {
    match subcmd {
        Some(s) => probe_help_chain(cmd, &[s], bin_path),
        None => probe_help_chain(cmd, &[], bin_path),
    }
}

pub fn probe_help_chain(
    cmd: &str,
    subcmds: &[&str],
    bin_path: Option<&Path>,
) -> (Vec<SubcmdSpec>, Vec<FlagSpec>) {
    if !is_safe_to_probe(cmd, bin_path) {
        return (Vec::new(), Vec::new());
    }
    for sub in subcmds {
        if sub.is_empty() || sub.starts_with('-') || sub.chars().any(char::is_control) {
            return (Vec::new(), Vec::new());
        }
    }
    let Some(bin) = bin_path else {
        return (Vec::new(), Vec::new());
    };

    if cmd == "git" {
        if let Some(&sub) = subcmds.first() {
            if subcmds.len() == 1 {
                if let Some(txt) = run_cmd_bounded(bin, &[sub, "-h"], &[], 2000, 262_144) {
                    return parse_help_output(&txt);
                }
                return (Vec::new(), Vec::new());
            }
        } else if let Some(txt) = run_cmd_bounded(bin, &["--help"], &[], 2000, 262_144) {
            return parse_help_output(&txt);
        }
    }

    if cmd == "cargo" && subcmds.is_empty() {
        let mut all_sub = Vec::new();
        let mut all_flags = Vec::new();
        if let Some(txt) = run_cmd_bounded(bin, &["--list"], &[], 2500, 262_144) {
            let (sc, _) = parse_help_output(&txt);
            all_sub.extend(sc);
        }
        if let Some(txt) = run_cmd_bounded(bin, &["--help"], &[], 2500, 262_144) {
            let (sc, fl) = parse_help_output(&txt);
            for s in sc {
                if !all_sub.iter().any(|e| e.name == s.name) {
                    all_sub.push(s);
                }
            }
            all_flags.extend(fl);
        }
        return (all_sub, all_flags);
    }

    let mut args: Vec<&str> = subcmds.to_vec();
    args.push("--help");
    if let Some(txt) = run_cmd_bounded(bin, &args, &[], 2500, 262_144) {
        let (sc, fl) = parse_help_output(&txt);
        if !sc.is_empty() || !fl.is_empty() {
            return (sc, fl);
        }
    }
    if !subcmds.is_empty() {
        let mut help_args = vec!["help"];
        help_args.extend_from_slice(subcmds);
        if let Some(txt) = run_cmd_bounded(bin, &help_args, &[], 2000, 131_072) {
            let (sc, fl) = parse_help_output(&txt);
            if !sc.is_empty() || !fl.is_empty() {
                return (sc, fl);
            }
        }
        return (Vec::new(), Vec::new());
    }
    for flag in ["-h", "-help"] {
        if let Some(txt) = run_cmd_bounded(bin, &[flag], &[], 2000, 131_072) {
            let (sc, fl) = parse_help_output(&txt);
            if !sc.is_empty() || !fl.is_empty() {
                return (sc, fl);
            }
        }
    }
    (Vec::new(), Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clap_and_git_and_fastfetch_and_hyprctl_help() {
        let cargo_sample = r#"
Installed Commands:
    build                Compile a local package and all of its dependencies
    check                Check a local package

Options:
      --message-format <FMT>
          Error format [possible values: human, short, json]
  -v, --verbose...
          Use verbose output
"#;
        let (sc, fl) = parse_help_output(cargo_sample);
        assert_eq!(sc.len(), 2);
        assert_eq!(sc[0].name, "build");
        assert_eq!(fl.len(), 2);
        assert_eq!(fl[0].long.as_deref(), Some("--message-format"));
        assert_eq!(fl[0].arg_hint.as_deref(), Some("<FMT>"));
        assert_eq!(fl[0].values, vec!["human", "short", "json"]);
        assert_eq!(fl[1].short.as_deref(), Some("-v"));

        let git_commit_h = r#"
    -q, --[no-]quiet      suppress summary after successful commit
    -m, --[no-]message <message>
                          commit message
"#;
        let (_, gfl) = parse_help_output(git_commit_h);
        assert_eq!(gfl.len(), 4);
        assert_eq!(gfl[0].short.as_deref(), Some("-q"));
        assert_eq!(gfl[0].long.as_deref(), Some("--quiet"));
        assert_eq!(gfl[1].long.as_deref(), Some("--no-quiet"));
        assert_eq!(gfl[2].short.as_deref(), Some("-m"));
        assert_eq!(gfl[2].long.as_deref(), Some("--message"));
        assert_eq!(gfl[2].arg_hint.as_deref(), Some("<message>"));

        let ff_help = r#"
Informative options:
  -h, --help <?command>: Display this help message
      --version-raw: Display the raw version string
"#;
        let (_, ffl) = parse_help_output(ff_help);
        assert_eq!(ffl.len(), 2);
        assert_eq!(ffl[0].short.as_deref(), Some("-h"));
        assert_eq!(ffl[0].long.as_deref(), Some("--help"));
        assert_eq!(ffl[0].arg_hint.as_deref(), Some("<?command>"));

        let hypr_help = r#"
Commands:
    activewindow        → Gets the active window
    dispatch <dispatcher> [args] → Issue a dispatch
"#;
        let (hsc, _) = parse_help_output(hypr_help);
        assert_eq!(hsc.len(), 2);
        assert_eq!(hsc[0].name, "activewindow");
        assert_eq!(hsc[1].name, "dispatch");

        let tab_help = "Options:\n\t-json\tOutput JSON format\n\t-timeout duration\tRequest timeout\n";
        let (_, tfl) = parse_help_output(tab_help);
        assert_eq!(tfl.len(), 2);
        assert_eq!(tfl[0].short.as_deref(), Some("-json"));
        assert_eq!(tfl[1].short.as_deref(), Some("-timeout"));

        let argparse_help = "positional arguments:\n  {start,stop,status}   Action\n";
        let (asc, _) = parse_help_output(argparse_help);
        assert_eq!(
            asc.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            vec!["start", "stop", "status"]
        );
    }

    #[test]
    fn test_is_safe_to_probe_trust_boundary() {
        assert!(!is_safe_to_probe("rm", Some(Path::new("/usr/bin/rm"))));
        assert!(!is_safe_to_probe("wipefs", Some(Path::new("/usr/sbin/wipefs"))));
        assert!(!is_safe_to_probe("-flag", Some(Path::new("/usr/bin/ls"))));
        assert!(!is_safe_to_probe("evil", Some(Path::new("/usr/bin-evil/evil"))));
        assert!(!is_safe_to_probe("evil", Some(Path::new("./local-script"))));
        if let Ok(home) = std::env::var("HOME") {
            let local_bin = Path::new(&home).join(".local/bin/zsh-suggestd");
            assert!(!is_safe_to_probe("zsh-suggestd", Some(&local_bin)));
            let cargo_bin = Path::new(&home).join(".cargo/bin/cargo");
            assert!(!is_safe_to_probe("cargo", Some(&cargo_bin)));
        }
        if Path::new("/usr/bin/ls").exists() {
            assert!(is_safe_to_probe("ls", Some(Path::new("/usr/bin/ls"))));
        }
    }
}
