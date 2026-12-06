use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use crate::model::{is_bidi_char, sanitize_field, CandidateKind, QueryItem};

const MAX_ETC_HOSTS_BYTES: u64 = 1_048_576;
const MAX_SSH_CONFIG_BYTES: u64 = 262_144;
const MAX_PROJECT_FILE_BYTES: u64 = 524_288;
const MAX_PROVIDER_ITEMS: usize = 200;

fn read_bounded_regular_file(path: &Path, max_bytes: u64) -> Option<String> {
    let pre_meta = fs::metadata(path).ok()?;
    if !pre_meta.is_file() {
        return None;
    }
    let file = File::open(path).ok()?;
    let fd_meta = file.metadata().ok()?;
    if !fd_meta.is_file() {
        return None;
    }
    let mut buf = Vec::with_capacity((fd_meta.len().min(max_bytes)) as usize);
    file.take(max_bytes).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn is_safe_provider_token(tok: &str) -> bool {
    if tok.is_empty() || tok.len() > 128 || tok.starts_with('-') {
        return false;
    }
    !tok.chars().any(|c| {
        c.is_control()
            || c.is_whitespace()
            || is_bidi_char(c)
            || matches!(
                c,
                ';' | '&' | '|' | '$' | '`' | '(' | ')' | '<' | '>' | '\\' | '\'' | '"' | '*'
                    | '?' | '{' | '}' | '[' | ']' | '!' | '#'
            )
    })
}

#[derive(Debug, Clone)]
pub struct SshHostEntry {
    pub alias: String,
    pub desc: String,
}

pub fn parse_ssh_config_str(content: &str) -> Vec<SshHostEntry> {
    let mut entries = Vec::new();
    let mut cur_aliases: Vec<String> = Vec::new();
    let mut cur_hostname: Option<String> = None;
    let mut cur_user: Option<String> = None;

    let flush = |aliases: &mut Vec<String>,
                 hn: &mut Option<String>,
                 user: &mut Option<String>,
                 out: &mut Vec<SshHostEntry>| {
        if aliases.is_empty() {
            *hn = None;
            *user = None;
            return;
        }
        let desc = match (user.take(), hn.take()) {
            (Some(u), Some(h)) => sanitize_field(&format!("{u}@{h} (~/.ssh/config)")),
            (None, Some(h)) => sanitize_field(&format!("{h} (~/.ssh/config)")),
            (Some(u), None) => sanitize_field(&format!("{u} (~/.ssh/config)")),
            (None, None) => "~/.ssh/config".to_string(),
        };
        for a in aliases.drain(..) {
            let clean_alias = sanitize_field(&a);
            if is_safe_provider_token(&clean_alias) && !out.iter().any(|e| e.alias == clean_alias) {
                out.push(SshHostEntry {
                    alias: clean_alias,
                    desc: desc.clone(),
                });
            }
        }
    };

    for raw in content.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else {
            continue;
        };
        let kl = key.to_ascii_lowercase();
        if kl == "host" {
            flush(&mut cur_aliases, &mut cur_hostname, &mut cur_user, &mut entries);
            for pat in parts {
                if pat.contains('*') || pat.contains('?') || pat.starts_with('!') {
                    continue;
                }
                cur_aliases.push(pat.to_string());
            }
        } else if kl == "match" {
            flush(&mut cur_aliases, &mut cur_hostname, &mut cur_user, &mut entries);
        } else if kl == "hostname" {
            if let Some(v) = parts.next() {
                cur_hostname = Some(v.to_string());
            }
        } else if kl == "user" {
            if let Some(v) = parts.next() {
                cur_user = Some(v.to_string());
            }
        }
    }
    flush(&mut cur_aliases, &mut cur_hostname, &mut cur_user, &mut entries);
    entries
}

fn load_etc_hosts() -> Vec<SshHostEntry> {
    let Some(content) = read_bounded_regular_file(Path::new("/etc/hosts"), MAX_ETC_HOSTS_BYTES) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw in content.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut cols = line.split_whitespace();
        let Some(ip) = cols.next() else {
            continue;
        };
        if ip.starts_with("127.") || ip == "::1" || ip.starts_with("ff0") || ip.starts_with("fe0") {
            continue;
        }
        for host in cols {
            if host == "localhost"
                || host.starts_with("ip6-")
                || !is_safe_provider_token(host)
                || !seen.insert(host.to_string())
            {
                continue;
            }
            out.push(SshHostEntry {
                alias: host.to_string(),
                desc: sanitize_field(&format!("{ip} (/etc/hosts)")),
            });
            if out.len() >= MAX_PROVIDER_ITEMS {
                return out;
            }
        }
    }
    out
}

pub fn get_ssh_hosts(prefix: &str) -> Vec<QueryItem> {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut items = Vec::new();
    let mut seen = HashSet::new();

    if !home.is_empty() {
        let cfg_path = Path::new(&home).join(".ssh/config");
        if let Some(content) = read_bounded_regular_file(&cfg_path, MAX_SSH_CONFIG_BYTES) {
            for e in parse_ssh_config_str(&content) {
                if e.alias.starts_with(prefix) && seen.insert(e.alias.clone()) {
                    items.push(QueryItem {
                        insert: e.alias.clone(),
                        label: e.alias,
                        kind: CandidateKind::Host,
                        desc: e.desc,
                    });
                    if items.len() >= MAX_PROVIDER_ITEMS {
                        return items;
                    }
                }
            }
        }
    }

    for e in load_etc_hosts() {
        if e.alias.starts_with(prefix) && seen.insert(e.alias.clone()) {
            items.push(QueryItem {
                insert: e.alias.clone(),
                label: e.alias,
                kind: CandidateKind::Host,
                desc: e.desc,
            });
            if items.len() >= MAX_PROVIDER_ITEMS {
                break;
            }
        }
    }

    items
}

fn scan_unit_dirs(dirs: &[String], prefix: &str) -> Vec<QueryItem> {
    let mut units: Vec<(String, String)> = Vec::new();
    let mut seen = HashSet::new();
    for dir in dirs {
        let Ok(rd) = fs::read_dir(dir) else {
            continue;
        };
        let clean_dir = sanitize_field(dir);
        for entry in rd.flatten() {
            let fname = match entry.file_name().into_string() {
                Ok(s) => s,
                Err(_) => continue,
            };
            if !(fname.ends_with(".service")
                || fname.ends_with(".timer")
                || fname.ends_with(".path")
                || fname.ends_with(".socket"))
            {
                continue;
            }
            if !fname.starts_with(prefix) || !is_safe_provider_token(&fname) {
                continue;
            }
            if seen.insert(fname.clone()) {
                units.push((fname, clean_dir.clone()));
            }
        }
    }
    units.sort_by(|a, b| a.0.cmp(&b.0));
    units.truncate(MAX_PROVIDER_ITEMS);
    units
        .into_iter()
        .map(|(u, dir)| QueryItem {
            insert: u.clone(),
            label: u,
            kind: CandidateKind::Unit,
            desc: dir,
        })
        .collect()
}

pub fn get_systemd_units(user_mode: bool, prefix: &str) -> Vec<QueryItem> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    if user_mode {
        scan_unit_dirs(
            &[
                format!("{home}/.config/systemd/user"),
                "/usr/lib/systemd/user".to_string(),
                "/etc/systemd/user".to_string(),
            ],
            prefix,
        )
    } else {
        scan_unit_dirs(
            &[
                "/etc/systemd/system".to_string(),
                "/usr/lib/systemd/system".to_string(),
                "/lib/systemd/system".to_string(),
            ],
            prefix,
        )
    }
}

pub fn get_makefile_targets(cwd: &str, prefix: &str) -> Vec<QueryItem> {
    let cwd_path = Path::new(cwd);
    let mk = if cwd_path.join("Makefile").is_file() {
        cwd_path.join("Makefile")
    } else if cwd_path.join("makefile").is_file() {
        cwd_path.join("makefile")
    } else {
        return Vec::new();
    };
    let Some(content) = read_bounded_regular_file(&mk, MAX_PROJECT_FILE_BYTES) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for line in content.lines() {
        if line.starts_with('\t') || line.starts_with(' ') || line.starts_with('#') {
            continue;
        }
        let Some((left, _)) = line.split_once(':') else {
            continue;
        };
        if left.contains('=') || left.contains('$') || left.contains('%') || left.starts_with('.') {
            continue;
        }
        let target = left.trim();
        if is_safe_provider_token(target)
            && target.starts_with(prefix)
            && seen.insert(target.to_string())
        {
            items.push(QueryItem {
                insert: target.to_string(),
                label: target.to_string(),
                kind: CandidateKind::Target,
                desc: "Makefile target".to_string(),
            });
            if items.len() >= MAX_PROVIDER_ITEMS {
                break;
            }
        }
    }
    items
}

pub fn get_package_json_scripts(cwd: &str, prefix: &str) -> Vec<QueryItem> {
    let pkg = Path::new(cwd).join("package.json");
    let Some(content) = read_bounded_regular_file(&pkg, MAX_PROJECT_FILE_BYTES) else {
        return Vec::new();
    };
    let Some(pos) = content.find("\"scripts\"") else {
        return Vec::new();
    };
    let rest = &content[pos + "\"scripts\"".len()..];
    let Some(open_brace) = rest.find('{') else {
        return Vec::new();
    };
    let block = &rest[open_brace + 1..];

    let mut items = Vec::new();
    let mut depth = 1i32;
    let mut in_str = false;
    let mut esc = false;
    let mut is_key_pos = true;
    let mut cur = String::new();
    let mut last_key: Option<String> = None;

    for ch in block.chars() {
        if in_str {
            if esc {
                cur.push(ch);
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
                if depth == 1 {
                    if is_key_pos {
                        last_key = Some(std::mem::take(&mut cur));
                    } else if let Some(k) = last_key.take() {
                        if k.starts_with(prefix) && is_safe_provider_token(&k) {
                            items.push(QueryItem {
                                insert: k.clone(),
                                label: k,
                                kind: CandidateKind::Target,
                                desc: sanitize_field(&cur),
                            });
                            if items.len() >= MAX_PROVIDER_ITEMS {
                                break;
                            }
                        }
                        cur.clear();
                    }
                } else {
                    cur.clear();
                }
            } else {
                cur.push(ch);
            }
            continue;
        }
        match ch {
            '"' => {
                in_str = true;
                cur.clear();
            }
            ':' if depth == 1 => {
                is_key_pos = false;
            }
            ',' if depth == 1 => {
                is_key_pos = true;
                last_key = None;
            }
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
    }
    items
}

pub fn dynamic_targets(
    cmd: &str,
    subcmd: Option<&str>,
    args: &[String],
    cwd: &str,
    prefix: &str,
) -> Vec<QueryItem> {
    if matches!(cmd, "ssh" | "scp" | "sftp") {
        // Check whether a positional host token was already supplied (skipping `-p <val>` option args)
        let mut skip_next = false;
        let mut has_positional_target = false;
        for a in args {
            if skip_next {
                skip_next = false;
                continue;
            }
            if a == "--" {
                break;
            }
            if a.starts_with('-') && a.len() >= 2 {
                if a.len() == 2 && "BbcDEeFIiJLlmOopQRSWw".contains(a.chars().nth(1).unwrap_or(' '))
                {
                    skip_next = true;
                }
                continue;
            }
            has_positional_target = true;
        }
        let expect_opt_val = args
            .last()
            .map(|a| {
                a.starts_with('-')
                    && a.len() == 2
                    && "BbcDEeFIiJLlmOopQRSWw".contains(a.chars().nth(1).unwrap_or(' '))
            })
            .unwrap_or(false);
        if !(cmd == "ssh" && has_positional_target) && !expect_opt_val && !prefix.starts_with('-') {
            return get_ssh_hosts(prefix);
        }
    }

    if cmd == "systemctl" {
        if let Some(sub) = subcmd {
            if matches!(
                sub,
                "status"
                    | "start"
                    | "stop"
                    | "restart"
                    | "reload"
                    | "enable"
                    | "disable"
                    | "cat"
                    | "is-active"
                    | "is-enabled"
                    | "is-failed"
                    | "mask"
                    | "unmask"
                    | "show"
                    | "kill"
            ) && !prefix.starts_with('-')
            {
                let user_mode = args.iter().any(|a| a == "--user");
                return get_systemd_units(user_mode, prefix);
            }
        }
    }

    if cmd == "make" && !prefix.starts_with('-') {
        return get_makefile_targets(cwd, prefix);
    }

    if matches!(cmd, "npm" | "pnpm" | "yarn")
        && (subcmd == Some("run") || args.iter().any(|a| a == "run"))
        && !prefix.starts_with('-')
    {
        return get_package_json_scripts(cwd, prefix);
    }

    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ssh_config_parser() {
        let cfg = r#"
Host *
    ServerAliveInterval 60

Host example-pi
    HostName 192.0.2.10
    User alice
"#;
        let hosts = parse_ssh_config_str(cfg);
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].alias, "example-pi");
        assert!(hosts[0].desc.contains("192.0.2.10"));
    }

    #[test]
    fn test_providers_bounded_reads_and_sanitization() {
        let dir = format!("/tmp/zsh-suggestd-provtest-{}", std::process::id());
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        fs::write(
            format!("{dir}/Makefile"),
            "build:\n\techo ok\n$(id):\n\techo bad\nevil;rm:\n\techo bad\n\x1b[31mred:\n\techo bad\n",
        )
        .unwrap();
        let mtargets = get_makefile_targets(&dir, "");
        assert_eq!(mtargets.len(), 1);
        assert_eq!(mtargets[0].insert, "build");

        fs::write(
            format!("{dir}/package.json"),
            r#"{"scripts":{"test:unit":"cargo test","evil;id":"rm -rf","$(whoami)":"echo","ctrl\u001b[31m":"echo"}}"#,
        )
        .unwrap();
        let scripts = get_package_json_scripts(&dir, "");
        assert_eq!(scripts.len(), 1);
        assert_eq!(scripts[0].insert, "test:unit");

        let huge_path = Path::new(&dir).join("huge.txt");
        fs::write(&huge_path, vec![b'a'; 1024]).unwrap();
        let read_cap = read_bounded_regular_file(&huge_path, 128).unwrap();
        assert_eq!(read_cap.len(), 128);

        let _ = fs::remove_dir_all(&dir);
    }
}
