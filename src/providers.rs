use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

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

fn expand_ssh_include_pattern(pattern: &str, ssh_dir: &Path, home: &str) -> Vec<PathBuf> {
    let raw = pattern.trim().trim_matches(['"', '\'']);
    if raw.is_empty() || raw.contains("..") {
        return Vec::new();
    }
    let expanded = if let Some(rest) = raw.strip_prefix("~/") {
        if home.is_empty() {
            return Vec::new();
        }
        Path::new(home).join(rest)
    } else if raw.starts_with('/') {
        PathBuf::from(raw)
    } else {
        ssh_dir.join(raw)
    };

    let s = expanded.to_string_lossy();
    if !s.contains('*') && !s.contains('?') {
        return vec![expanded];
    }

    // Simple safe single-directory wildcard expansion (e.g. ~/.ssh/conf.d/*.conf or config.d/*)
    let Some(parent) = expanded.parent() else {
        return Vec::new();
    };
    let Some(pat_name) = expanded.file_name().and_then(|f| f.to_str()) else {
        return Vec::new();
    };
    if parent.to_string_lossy().contains('*') || parent.to_string_lossy().contains('?') {
        return Vec::new();
    }
    let Ok(rd) = fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut matched = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if let Some(name) = p.file_name().and_then(|f| f.to_str()) {
            let ok = if pat_name == "*" {
                true
            } else if let Some((pre, suf)) = pat_name.split_once('*') {
                name.starts_with(pre) && name.ends_with(suf) && name.len() >= pre.len() + suf.len()
            } else {
                name == pat_name
            };
            if ok {
                matched.push(p);
            }
        }
    }
    matched.sort();
    matched
}

fn collect_ssh_config_recursive(
    cfg_path: &Path,
    ssh_dir: &Path,
    home: &str,
    depth: u8,
    visited: &mut HashSet<PathBuf>,
    out: &mut Vec<SshHostEntry>,
) {
    if depth > 2 || visited.len() >= 32 {
        return;
    }
    let canonical = fs::canonicalize(cfg_path).unwrap_or_else(|_| cfg_path.to_path_buf());
    if !visited.insert(canonical) {
        return;
    }
    let Some(content) = read_bounded_regular_file(cfg_path, MAX_SSH_CONFIG_BYTES) else {
        return;
    };
    out.extend(parse_ssh_config_str(&content));
    for raw in content.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else {
            continue;
        };
        if key.eq_ignore_ascii_case("include") {
            for pat in parts {
                for inc_path in expand_ssh_include_pattern(pat, ssh_dir, home) {
                    collect_ssh_config_recursive(&inc_path, ssh_dir, home, depth + 1, visited, out);
                    if visited.len() >= 32 {
                        return;
                    }
                }
            }
        }
    }
}

pub fn parse_ssh_config_with_includes(cfg_path: &Path, ssh_dir: &Path, home: &str) -> Vec<SshHostEntry> {
    let mut visited = HashSet::new();
    let mut out = Vec::new();
    collect_ssh_config_recursive(cfg_path, ssh_dir, home, 0, &mut visited, &mut out);
    out
}

pub fn parse_known_hosts_str(content: &str) -> Vec<SshHostEntry> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('@') || line.starts_with("|1|") {
            continue;
        }
        let Some(hosts_col) = line.split_whitespace().next() else {
            continue;
        };
        for item in hosts_col.split(',') {
            let trimmed = item.trim();
            if trimmed.is_empty() || trimmed.starts_with('!') || trimmed.contains('*') {
                continue;
            }
            let host = if let Some(inner) = trimmed.strip_prefix('[') {
                inner.split(']').next().unwrap_or(trimmed)
            } else {
                trimmed
            };
            let clean = sanitize_field(host);
            if is_safe_provider_token(&clean) && seen.insert(clean.clone()) {
                out.push(SshHostEntry {
                    alias: clean,
                    desc: "~/.ssh/known_hosts".to_string(),
                });
                if out.len() >= MAX_PROVIDER_ITEMS {
                    return out;
                }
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
        let ssh_dir = Path::new(&home).join(".ssh");
        let cfg_path = ssh_dir.join("config");
        for e in parse_ssh_config_with_includes(&cfg_path, &ssh_dir, &home) {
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

        let known_path = ssh_dir.join("known_hosts");
        if let Some(known_txt) = read_bounded_regular_file(&known_path, MAX_ETC_HOSTS_BYTES) {
            for e in parse_known_hosts_str(&known_txt) {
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
        let mut dirs = Vec::new();
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            let xp = Path::new(&xdg);
            if xp.is_absolute() {
                dirs.push(xp.join("systemd/user").to_string_lossy().into_owned());
            }
        }
        dirs.push(format!("{home}/.config/systemd/user"));
        dirs.push(format!("{home}/.local/share/systemd/user"));
        dirs.push("/etc/systemd/user".to_string());
        dirs.push("/usr/lib/systemd/user".to_string());
        dirs.push("/run/systemd/user".to_string());
        scan_unit_dirs(&dirs, prefix)
    } else {
        scan_unit_dirs(
            &[
                "/etc/systemd/system".to_string(),
                "/usr/lib/systemd/system".to_string(),
                "/lib/systemd/system".to_string(),
                "/run/systemd/system".to_string(),
            ],
            prefix,
        )
    }
}

pub fn get_openrc_services(prefix: &str) -> Vec<QueryItem> {
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for dir in ["/etc/init.d", "/usr/local/etc/rc.d"] {
        let Ok(rd) = fs::read_dir(dir) else {
            continue;
        };
        let clean_dir = sanitize_field(dir);
        for entry in rd.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let Ok(fname) = entry.file_name().into_string() else {
                continue;
            };
            if matches!(fname.as_str(), "README" | "functions" | "rc" | "rcS")
                || fname.ends_with(".sh")
                || !fname.starts_with(prefix)
                || !is_safe_provider_token(&fname)
            {
                continue;
            }
            if seen.insert(fname.clone()) {
                items.push(QueryItem {
                    insert: fname.clone(),
                    label: fname,
                    kind: CandidateKind::Unit,
                    desc: clean_dir.clone(),
                });
            }
        }
    }
    items.sort_by(|a, b| a.label.cmp(&b.label));
    items.truncate(MAX_PROVIDER_ITEMS);
    items
}

pub fn get_launchd_services(prefix: &str) -> Vec<QueryItem> {
    let mut dirs = vec![
        "/Library/LaunchDaemons".to_string(),
        "/Library/LaunchAgents".to_string(),
    ];
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            dirs.push(format!("{home}/Library/LaunchAgents"));
        }
    }
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for dir in dirs {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        let clean_dir = sanitize_field(&dir);
        for entry in rd.flatten() {
            let Ok(fname) = entry.file_name().into_string() else {
                continue;
            };
            let Some(svc) = fname.strip_suffix(".plist") else {
                continue;
            };
            if !svc.starts_with(prefix) || !is_safe_provider_token(svc) {
                continue;
            }
            if seen.insert(svc.to_string()) {
                items.push(QueryItem {
                    insert: svc.to_string(),
                    label: svc.to_string(),
                    kind: CandidateKind::Unit,
                    desc: clean_dir.clone(),
                });
            }
        }
    }
    items.sort_by(|a, b| a.label.cmp(&b.label));
    items.truncate(MAX_PROVIDER_ITEMS);
    items
}

pub fn get_makefile_targets(cwd: &str, prefix: &str) -> Vec<QueryItem> {
    let cwd_path = Path::new(cwd);
    let mk = if cwd_path.join("Makefile").is_file() {
        cwd_path.join("Makefile")
    } else if cwd_path.join("makefile").is_file() {
        cwd_path.join("makefile")
    } else if cwd_path.join("GNUmakefile").is_file() {
        cwd_path.join("GNUmakefile")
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

fn extract_json_string_map(content: &str, key: &str, prefix: &str, fallback_desc: &str) -> Vec<QueryItem> {
    let needle = format!("\"{key}\"");
    let Some(pos) = content.find(&needle) else {
        return Vec::new();
    };
    let rest = &content[pos + needle.len()..];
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
                            let d = sanitize_field(&cur);
                            items.push(QueryItem {
                                insert: k.clone(),
                                label: k,
                                kind: CandidateKind::Target,
                                desc: if d.is_empty() { fallback_desc.to_string() } else { d },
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

pub fn get_package_json_scripts(cwd: &str, prefix: &str) -> Vec<QueryItem> {
    let pkg = Path::new(cwd).join("package.json");
    let Some(content) = read_bounded_regular_file(&pkg, MAX_PROJECT_FILE_BYTES) else {
        return Vec::new();
    };
    extract_json_string_map(&content, "scripts", prefix, "package.json script")
}

pub fn get_deno_tasks(cwd: &str, prefix: &str) -> Vec<QueryItem> {
    let cwd_path = Path::new(cwd);
    for name in ["deno.json", "deno.jsonc"] {
        let p = cwd_path.join(name);
        if let Some(content) = read_bounded_regular_file(&p, MAX_PROJECT_FILE_BYTES) {
            let items = extract_json_string_map(&content, "tasks", prefix, "deno task");
            if !items.is_empty() {
                return items;
            }
        }
    }
    Vec::new()
}

pub fn get_just_recipes(cwd: &str, prefix: &str) -> Vec<QueryItem> {
    let cwd_path = Path::new(cwd);
    let jf = ["justfile", "Justfile", ".justfile"]
        .iter()
        .map(|n| cwd_path.join(n))
        .find(|p| p.is_file());
    let Some(path) = jf else {
        return Vec::new();
    };
    let Some(content) = read_bounded_regular_file(&path, MAX_PROJECT_FILE_BYTES) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut prev_comment = String::new();
    for raw in content.lines() {
        let trimmed = raw.trim();
        if let Some(comment) = trimmed.strip_prefix('#') {
            prev_comment = sanitize_field(comment.trim());
            continue;
        }
        if raw.starts_with(' ') || raw.starts_with('\t') || trimmed.is_empty() || trimmed.starts_with('[') {
            if !trimmed.starts_with('[') {
                prev_comment.clear();
            }
            continue;
        }
        if let Some((lhs, rhs)) = raw.split_once(':') {
            if rhs.starts_with('=') {
                prev_comment.clear();
                continue;
            }
            let head = lhs.trim_start_matches('@').split_whitespace().next().unwrap_or("");
            if !matches!(head, "alias" | "set" | "export" | "if" | "mod" | "import")
                && head.starts_with(prefix)
                && is_safe_provider_token(head)
                && seen.insert(head.to_string())
            {
                items.push(QueryItem {
                    insert: head.to_string(),
                    label: head.to_string(),
                    kind: CandidateKind::Target,
                    desc: if prev_comment.is_empty() {
                        "just recipe".to_string()
                    } else {
                        prev_comment.clone()
                    },
                });
                if items.len() >= MAX_PROVIDER_ITEMS {
                    break;
                }
            }
        }
        prev_comment.clear();
    }
    items
}

fn extract_yaml_section_keys(content: &str, section: &str, prefix: &str, desc: &str) -> Vec<QueryItem> {
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut in_section = false;
    let mut child_indent: Option<usize> = None;

    for raw in content.lines() {
        let no_comment = raw.split('#').next().unwrap_or("");
        let trimmed = no_comment.trim();
        if trimmed.is_empty() {
            continue;
        }
        let indent = no_comment.len() - no_comment.trim_start_matches(' ').len();
        if !in_section {
            if indent == 0 && trimmed.trim_end_matches(':') == section && trimmed.ends_with(':') {
                in_section = true;
            }
            continue;
        }
        if indent == 0 {
            break;
        }
        let target_indent = match child_indent {
            Some(ci) => ci,
            None => {
                child_indent = Some(indent);
                indent
            }
        };
        if indent != target_indent {
            continue;
        }
        if let Some((k, _)) = trimmed.split_once(':') {
            let key = k.trim().trim_matches(['"', '\'']);
            if key.starts_with(prefix) && is_safe_provider_token(key) && seen.insert(key.to_string()) {
                items.push(QueryItem {
                    insert: key.to_string(),
                    label: key.to_string(),
                    kind: CandidateKind::Target,
                    desc: desc.to_string(),
                });
                if items.len() >= MAX_PROVIDER_ITEMS {
                    break;
                }
            }
        }
    }
    items
}

pub fn get_taskfile_targets(cwd: &str, prefix: &str) -> Vec<QueryItem> {
    let cwd_path = Path::new(cwd);
    for name in ["Taskfile.yml", "Taskfile.yaml", "taskfile.yml", "taskfile.yaml"] {
        let p = cwd_path.join(name);
        if let Some(content) = read_bounded_regular_file(&p, MAX_PROJECT_FILE_BYTES) {
            let items = extract_yaml_section_keys(&content, "tasks", prefix, "Taskfile task");
            if !items.is_empty() {
                return items;
            }
        }
    }
    Vec::new()
}

pub fn get_compose_services(cwd: &str, prefix: &str) -> Vec<QueryItem> {
    let cwd_path = Path::new(cwd);
    for name in ["compose.yml", "compose.yaml", "docker-compose.yml", "docker-compose.yaml"] {
        let p = cwd_path.join(name);
        if let Some(content) = read_bounded_regular_file(&p, MAX_PROJECT_FILE_BYTES) {
            let items = extract_yaml_section_keys(&content, "services", prefix, "compose service");
            if !items.is_empty() {
                return items;
            }
        }
    }
    Vec::new()
}

pub fn get_pyproject_scripts(cwd: &str, prefix: &str) -> Vec<QueryItem> {
    let p = Path::new(cwd).join("pyproject.toml");
    let Some(content) = read_bounded_regular_file(&p, MAX_PROJECT_FILE_BYTES) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut cur_sec = String::new();
    for raw in content.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && !line.starts_with("[[") && line.ends_with(']') {
            cur_sec = line[1..line.len() - 1].trim().to_string();
            continue;
        }
        if matches!(
            cur_sec.as_str(),
            "project.scripts" | "tool.poetry.scripts" | "tool.pdm.scripts" | "tool.poe.tasks"
        ) {
            if let Some((k, v)) = line.split_once('=') {
                let name = k.trim().trim_matches(['"', '\'']);
                if name.starts_with(prefix)
                    && is_safe_provider_token(name)
                    && seen.insert(name.to_string())
                {
                    items.push(QueryItem {
                        insert: name.to_string(),
                        label: name.to_string(),
                        kind: CandidateKind::Target,
                        desc: sanitize_field(&format!("{cur_sec}: {}", v.trim())),
                    });
                    if items.len() >= MAX_PROVIDER_ITEMS {
                        break;
                    }
                }
            }
        }
    }
    items
}

pub fn get_cargo_targets(cwd: &str, want_examples: bool, prefix: &str) -> Vec<QueryItem> {
    let cwd_path = Path::new(cwd);
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let want_header = if want_examples { "[[example]]" } else { "[[bin]]" };
    let default_dir = if want_examples { "examples" } else { "src/bin" };
    let label_desc = if want_examples { "Cargo example" } else { "Cargo binary" };

    let toml_path = cwd_path.join("Cargo.toml");
    if let Some(content) = read_bounded_regular_file(&toml_path, MAX_PROJECT_FILE_BYTES) {
        let mut in_target_sec = false;
        for raw in content.lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.starts_with('[') {
                in_target_sec = line == want_header;
                continue;
            }
            if in_target_sec {
                if let Some((k, v)) = line.split_once('=') {
                    if k.trim() == "name" {
                        let name = v.trim().trim_matches(['"', '\'']);
                        if name.starts_with(prefix)
                            && is_safe_provider_token(name)
                            && seen.insert(name.to_string())
                        {
                            items.push(QueryItem {
                                insert: name.to_string(),
                                label: name.to_string(),
                                kind: CandidateKind::Target,
                                desc: label_desc.to_string(),
                            });
                        }
                    }
                }
            }
        }
    }

    if let Ok(rd) = fs::read_dir(cwd_path.join(default_dir)) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) == Some("rs") {
                if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                    if stem.starts_with(prefix)
                        && is_safe_provider_token(stem)
                        && seen.insert(stem.to_string())
                    {
                        items.push(QueryItem {
                            insert: stem.to_string(),
                            label: stem.to_string(),
                            kind: CandidateKind::Target,
                            desc: format!("{default_dir}/{stem}.rs"),
                        });
                    }
                }
            }
        }
    }
    items.sort_by(|a, b| a.label.cmp(&b.label));
    items.truncate(MAX_PROVIDER_ITEMS);
    items
}

fn find_git_dir(cwd: &Path) -> Option<PathBuf> {
    let mut cur = Some(cwd);
    for _ in 0..16 {
        let dir = cur?;
        let dot_git = dir.join(".git");
        if dot_git.is_dir() {
            return Some(dot_git);
        }
        if dot_git.is_file() {
            if let Some(txt) = read_bounded_regular_file(&dot_git, 4096) {
                for line in txt.lines() {
                    if let Some(rest) = line.trim().strip_prefix("gitdir:") {
                        let raw = rest.trim();
                        if raw.is_empty() || raw.chars().any(char::is_control) {
                            return None;
                        }
                        let p = Path::new(raw);
                        return Some(if p.is_absolute() { p.to_path_buf() } else { dir.join(p) });
                    }
                }
            }
        }
        cur = dir.parent();
    }
    None
}

fn scan_git_ref_dir(base: &Path, rel_prefix: &str, depth: u8, out: &mut Vec<(String, &'static str)>, desc: &'static str) {
    if depth > 4 || out.len() >= MAX_PROVIDER_ITEMS {
        return;
    }
    let Ok(rd) = fs::read_dir(base) else {
        return;
    };
    for entry in rd.flatten() {
        let Ok(fname) = entry.file_name().into_string() else {
            continue;
        };
        if fname.starts_with('.') {
            continue;
        }
        let full = if rel_prefix.is_empty() {
            fname.clone()
        } else {
            format!("{rel_prefix}/{fname}")
        };
        let p = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            scan_git_ref_dir(&p, &full, depth + 1, out, desc);
        } else if ft.is_file() && full != "HEAD" {
            out.push((full, desc));
        }
    }
}

pub fn get_git_refs(cwd: &str, want_remotes: bool, want_tags_only: bool, prefix: &str) -> Vec<QueryItem> {
    let Some(git_dir) = find_git_dir(Path::new(cwd)) else {
        return Vec::new();
    };
    let mut raw_refs: Vec<(String, &'static str)> = Vec::new();

    if want_remotes {
        if let Some(cfg) = read_bounded_regular_file(&git_dir.join("config"), MAX_SSH_CONFIG_BYTES) {
            for line in cfg.lines() {
                let t = line.trim();
                if let Some(rest) = t.strip_prefix("[remote \"") {
                    if let Some(name) = rest.strip_suffix("\"]") {
                        raw_refs.push((name.to_string(), "git remote"));
                    }
                }
            }
        }
    }

    if want_tags_only {
        scan_git_ref_dir(&git_dir.join("refs/tags"), "", 0, &mut raw_refs, "git tag");
    } else {
        scan_git_ref_dir(&git_dir.join("refs/heads"), "", 0, &mut raw_refs, "git branch");
        scan_git_ref_dir(&git_dir.join("refs/tags"), "", 0, &mut raw_refs, "git tag");
        if !want_remotes {
            scan_git_ref_dir(&git_dir.join("refs/remotes"), "", 0, &mut raw_refs, "remote branch");
        }
    }

    if let Some(packed) = read_bounded_regular_file(&git_dir.join("packed-refs"), MAX_PROJECT_FILE_BYTES) {
        for line in packed.lines() {
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') || t.starts_with('^') {
                continue;
            }
            if let Some((_, ref_path)) = t.split_once(' ') {
                if let Some(b) = ref_path.strip_prefix("refs/heads/") {
                    if !want_tags_only {
                        raw_refs.push((b.to_string(), "git branch"));
                    }
                } else if let Some(tag) = ref_path.strip_prefix("refs/tags/") {
                    raw_refs.push((tag.to_string(), "git tag"));
                } else if !want_tags_only && !want_remotes {
                    if let Some(rb) = ref_path.strip_prefix("refs/remotes/") {
                        raw_refs.push((rb.to_string(), "remote branch"));
                    }
                }
            }
        }
    }

    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for (name, desc) in raw_refs {
        let clean = sanitize_field(&name);
        if clean.starts_with(prefix)
            && is_safe_provider_token(&clean)
            && seen.insert(clean.clone())
        {
            items.push(QueryItem {
                insert: clean.clone(),
                label: clean,
                kind: CandidateKind::Target,
                desc: desc.to_string(),
            });
            if items.len() >= MAX_PROVIDER_ITEMS {
                break;
            }
        }
    }
    items
}

pub fn parse_kubeconfig_items(content: &str, want_namespaces: bool, prefix: &str) -> Vec<QueryItem> {
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut in_contexts = false;

    for raw in content.lines() {
        let no_comment = raw.split('#').next().unwrap_or("");
        let trimmed = no_comment.trim();
        if trimmed.is_empty() {
            continue;
        }
        let indent = no_comment.len() - no_comment.trim_start_matches(' ').len();
        if indent == 0 && !trimmed.starts_with('-') {
            in_contexts = trimmed == "contexts:";
        }
        if want_namespaces {
            let key_val = trimmed.trim_start_matches('-').trim();
            if let Some(ns) = key_val.strip_prefix("namespace:") {
                let val = sanitize_field(ns.trim().trim_matches(['"', '\'']));
                if val.starts_with(prefix) && is_safe_provider_token(&val) && seen.insert(val.clone()) {
                    items.push(QueryItem {
                        insert: val.clone(),
                        label: val,
                        kind: CandidateKind::Target,
                        desc: "k8s namespace".to_string(),
                    });
                }
            }
        } else if in_contexts {
            let key_val = trimmed.trim_start_matches('-').trim();
            if let Some(ctx) = key_val.strip_prefix("name:") {
                let val = sanitize_field(ctx.trim().trim_matches(['"', '\'']));
                if val.starts_with(prefix) && is_safe_provider_token(&val) && seen.insert(val.clone()) {
                    items.push(QueryItem {
                        insert: val.clone(),
                        label: val,
                        kind: CandidateKind::Target,
                        desc: "k8s context".to_string(),
                    });
                }
            }
        }
        if items.len() >= MAX_PROVIDER_ITEMS {
            break;
        }
    }
    items
}

fn get_kube_items(want_namespaces: bool, prefix: &str) -> Vec<QueryItem> {
    let path = std::env::var("KUBECONFIG")
        .ok()
        .and_then(|v| v.split(':').find(|s| !s.is_empty()).map(PathBuf::from))
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .filter(|h| !h.is_empty())
                .map(|h| Path::new(&h).join(".kube/config"))
        });
    let Some(cfg_path) = path else {
        return Vec::new();
    };
    let Some(content) = read_bounded_regular_file(&cfg_path, MAX_PROJECT_FILE_BYTES) else {
        return Vec::new();
    };
    parse_kubeconfig_items(&content, want_namespaces, prefix)
}

#[allow(dead_code)]
pub fn dynamic_targets(
    cmd: &str,
    subcmd: Option<&str>,
    args: &[String],
    cwd: &str,
    prefix: &str,
) -> Vec<QueryItem> {
    match subcmd {
        Some(s) => dynamic_targets_chain(cmd, &[s], args, cwd, prefix),
        None => dynamic_targets_chain(cmd, &[], args, cwd, prefix),
    }
}

pub fn dynamic_targets_chain(
    cmd: &str,
    subcmds: &[&str],
    args: &[String],
    cwd: &str,
    prefix: &str,
) -> Vec<QueryItem> {
    let sub0 = subcmds.first().copied();
    let sub1 = subcmds.get(1).copied();
    let last_arg = args.last().map(|s| s.as_str());

    if cmd == "__service_auto__" {
        if Path::new("/run/systemd/system").exists() {
            let user_mode = args.iter().any(|a| a == "--user");
            return get_systemd_units(user_mode, prefix);
        }
        if cfg!(target_os = "macos") {
            return get_launchd_services(prefix);
        }
        return get_openrc_services(prefix);
    }

    if matches!(cmd, "ssh" | "scp" | "sftp" | "rsync" | "mosh" | "ssh-copy-id" | "sshfs") {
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
        let expect_opt_val = last_arg
            .map(|a| {
                a.starts_with('-')
                    && a.len() == 2
                    && "BbcDEeFIiJLlmOopQRSWw".contains(a.chars().nth(1).unwrap_or(' '))
            })
            .unwrap_or(false);
        let single_host_cmd = matches!(cmd, "ssh" | "mosh" | "ssh-copy-id");
        if !(single_host_cmd && has_positional_target) && !expect_opt_val && !prefix.starts_with('-') {
            return get_ssh_hosts(prefix);
        }
    }

    if cmd == "systemctl" {
        if let Some(sub) = sub0 {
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

    if cmd == "journalctl" && matches!(last_arg, Some("-u" | "--unit")) && !prefix.starts_with('-') {
        let user_mode = args.iter().any(|a| a == "--user");
        return get_systemd_units(user_mode, prefix);
    }

    if matches!(cmd, "rc-service" | "service") && !prefix.starts_with('-') {
        return get_openrc_services(prefix);
    }

    if (cmd == "launchctl" || (cmd == "brew" && sub0 == Some("services"))) && !prefix.starts_with('-') {
        return get_launchd_services(prefix);
    }

    if cmd == "make" && !prefix.starts_with('-') {
        return get_makefile_targets(cwd, prefix);
    }

    if cmd == "just" && !prefix.starts_with('-') {
        return get_just_recipes(cwd, prefix);
    }

    if cmd == "task" && !prefix.starts_with('-') {
        return get_taskfile_targets(cwd, prefix);
    }

    if cmd == "deno" && sub0 == Some("task") && !prefix.starts_with('-') {
        return get_deno_tasks(cwd, prefix);
    }

    if ((matches!(cmd, "npm" | "pnpm" | "yarn") && (sub0 == Some("run") || args.iter().any(|a| a == "run")))
        || (cmd == "bun" && (sub0 == Some("run") || sub0.is_none() || args.iter().any(|a| a == "run"))))
        && !prefix.starts_with('-')
    {
        return get_package_json_scripts(cwd, prefix);
    }

    if matches!(cmd, "uv" | "poetry" | "pdm")
        && (sub0 == Some("run") || args.iter().any(|a| a == "run"))
        && !prefix.starts_with('-')
    {
        return get_pyproject_scripts(cwd, prefix);
    }

    if cmd == "cargo"
        && matches!(sub0, Some("run" | "build" | "test" | "bench"))
        && matches!(last_arg, Some("--bin" | "--example"))
        && !prefix.starts_with('-')
    {
        return get_cargo_targets(cwd, last_arg == Some("--example"), prefix);
    }

    if cmd == "git" && !prefix.starts_with('-') {
        if let Some(sub) = sub0 {
            let expects_flag_val = matches!(
                last_arg,
                Some("-C" | "-c" | "-m" | "-n" | "-F" | "-u" | "--git-dir" | "--work-tree")
            );
            if !expects_flag_val {
                let want_remotes = matches!(sub, "push" | "pull" | "fetch");
                let want_tags_only = sub == "tag";
                if want_remotes
                    || want_tags_only
                    || matches!(
                        sub,
                        "checkout"
                            | "switch"
                            | "merge"
                            | "rebase"
                            | "branch"
                            | "diff"
                            | "log"
                            | "cherry-pick"
                            | "reset"
                            | "revert"
                            | "show"
                    )
                {
                    return get_git_refs(cwd, want_remotes, want_tags_only, prefix);
                }
            }
        }
    }

    if ((matches!(cmd, "docker" | "podman")
        && sub0 == Some("compose")
        && matches!(
            sub1,
            Some("up" | "down" | "logs" | "exec" | "restart" | "stop" | "start" | "ps" | "build" | "pull")
        ))
        || (cmd == "docker-compose"
            && matches!(
                sub0,
                Some("up" | "down" | "logs" | "exec" | "restart" | "stop" | "start" | "ps" | "build" | "pull")
            )))
        && !prefix.starts_with('-')
    {
        return get_compose_services(cwd, prefix);
    }

    if (cmd == "kubectx" || (cmd == "kubectl" && (last_arg == Some("--context") || (sub0 == Some("config") && sub1 == Some("use-context")))))
        && !prefix.starts_with('-')
    {
        return get_kube_items(false, prefix);
    }

    if (cmd == "kubens" || (cmd == "kubectl" && matches!(last_arg, Some("-n" | "--namespace"))))
        && !prefix.starts_with('-')
    {
        return get_kube_items(true, prefix);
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
    fn test_ssh_include_and_known_hosts() {
        let dir = format!("/tmp/zsh-suggestd-sshtest-{}", std::process::id());
        let _ = fs::remove_dir_all(&dir);
        let ssh_dir = Path::new(&dir).join(".ssh");
        fs::create_dir_all(ssh_dir.join("conf.d")).unwrap();
        fs::write(ssh_dir.join("config"), "Include conf.d/*.conf\nHost main-box\n    HostName 10.0.0.1\n").unwrap();
        fs::write(ssh_dir.join("conf.d/prod.conf"), "Host prod-api\n    User deploy\n").unwrap();

        let all = parse_ssh_config_with_includes(&ssh_dir.join("config"), &ssh_dir, &dir);
        assert!(all.iter().any(|h| h.alias == "main-box"));
        assert!(all.iter().any(|h| h.alias == "prod-api"));

        let kh = parse_known_hosts_str(
            "|1|hashed== ssh-ed25519 AAAA\n[bastion.example.org]:2222,192.0.2.9 ssh-ed25519 AAAA\n",
        );
        assert_eq!(kh.len(), 2);
        assert_eq!(kh[0].alias, "bastion.example.org");
        assert_eq!(kh[1].alias, "192.0.2.9");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_git_compose_just_cargo_deno_pyproject_and_kube_providers() {
        let dir = format!("/tmp/zsh-suggestd-extprov-{}", std::process::id());
        let _ = fs::remove_dir_all(&dir);
        let root = Path::new(&dir);
        let git_real = root.join("real_git");
        fs::create_dir_all(git_real.join("refs/heads/feat")).unwrap();
        fs::create_dir_all(git_real.join("refs/tags")).unwrap();
        fs::create_dir_all(root.join("worktree")).unwrap();
        fs::write(root.join("worktree/.git"), "gitdir: ../real_git\n").unwrap();
        fs::write(git_real.join("refs/heads/main"), "deadbeef\n").unwrap();
        fs::write(git_real.join("refs/heads/feat/compat"), "deadbeef\n").unwrap();
        fs::write(git_real.join("refs/tags/v1.0.0"), "deadbeef\n").unwrap();
        fs::write(git_real.join("config"), "[remote \"origin\"]\n\turl = https://example.com/a.git\n").unwrap();

        let refs = dynamic_targets_chain("git", &["switch"], &[], root.join("worktree").to_str().unwrap(), "");
        assert!(refs.iter().any(|r| r.insert == "main"));
        assert!(refs.iter().any(|r| r.insert == "feat/compat"));
        assert!(refs.iter().any(|r| r.insert == "v1.0.0"));

        let remotes = dynamic_targets_chain("git", &["push"], &[], root.join("worktree").to_str().unwrap(), "");
        assert!(remotes.iter().any(|r| r.insert == "origin"));

        fs::write(root.join("compose.yml"), "services:\n  web:\n    image: nginx\n  db:\n    image: postgres\n").unwrap();
        let comp = dynamic_targets_chain("docker", &["compose", "logs"], &[], &dir, "");
        assert_eq!(comp.iter().map(|c| c.insert.as_str()).collect::<Vec<_>>(), vec!["web", "db"]);

        fs::write(root.join("justfile"), "# build release\nbuild target=\"debug\":\n    cargo build\n@test:\n    cargo test\n").unwrap();
        let justs = dynamic_targets_chain("just", &[], &[], &dir, "");
        assert!(justs.iter().any(|j| j.insert == "build"));
        assert!(justs.iter().any(|j| j.insert == "test"));

        fs::write(root.join("deno.json"), r#"{"tasks":{"dev":"deno run -A main.ts"}}"#).unwrap();
        let deno = dynamic_targets_chain("deno", &["task"], &[], &dir, "");
        assert_eq!(deno.iter().map(|d| d.insert.as_str()).collect::<Vec<_>>(), vec!["dev"]);

        fs::write(root.join("pyproject.toml"), "[project.scripts]\nmycli = \"pkg:main\"\n").unwrap();
        let py = dynamic_targets_chain("uv", &["run"], &[], &dir, "");
        assert_eq!(py.iter().map(|p| p.insert.as_str()).collect::<Vec<_>>(), vec!["mycli"]);

        fs::write(root.join("Cargo.toml"), "[[bin]]\nname = \"mybin\"\n").unwrap();
        let bins = dynamic_targets_chain("cargo", &["run"], &["--bin".to_string()], &dir, "");
        assert_eq!(bins.iter().map(|b| b.insert.as_str()).collect::<Vec<_>>(), vec!["mybin"]);

        let kube_yaml = "contexts:\n- name: prod-eu\n  context:\n    namespace: payments\n";
        let ctxs = parse_kubeconfig_items(kube_yaml, false, "");
        assert_eq!(ctxs.iter().map(|k| k.insert.as_str()).collect::<Vec<_>>(), vec!["prod-eu"]);
        let nss = parse_kubeconfig_items(kube_yaml, true, "");
        assert_eq!(nss.iter().map(|k| k.insert.as_str()).collect::<Vec<_>>(), vec!["payments"]);

        let _ = fs::remove_dir_all(&dir);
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
