use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::categories::{
    accepts_pipe_stdin, classify_command, curated_description, essential_rank, CATEGORIES,
    PIPE_RECIPES, RECIPES,
};
use crate::model::{sanitize_field, CandidateKind, QueryItem};
use crate::parsers::help_text::run_cmd_bounded;

#[derive(Debug, Clone)]
pub struct CommandMeta {
    pub path: Option<PathBuf>,
    pub mtime: u64,
    pub is_builtin: bool,
    pub has_spec: bool,
    pub has_man: bool,
    pub source_desc: String,
    pub category: &'static str,
    pub is_curated: bool,
    pub accepts_stdin: bool,
    pub summary: String,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct CommandIndex {
    pub commands: HashMap<String, CommandMeta>,
    pub zsh_specs: HashMap<String, Vec<PathBuf>>,
    pub fish_specs: HashMap<String, PathBuf>,
    pub bash_specs: HashMap<String, PathBuf>,
    pub man_pages: HashSet<String>,
}

const ZSH_BUILTINS: &[&str] = &[
    "cd", "pwd", "echo", "print", "printf", "export", "unset", "alias", "unalias", "source",
    "type", "which", "whence", "jobs", "fg", "bg", "disown", "history", "fc", "pushd", "popd",
    "dirs", "read", "set", "setopt", "unsetopt", "bindkey", "typeset", "local", "return", "exit",
    "eval", "exec", "command", "builtin", "noglob", "nocorrect", "time", "kill", "ulimit",
    "umask", "hash", "rehash", "zmodload", "autoload", "zle",
];

#[allow(dead_code)]
pub fn file_mtime_secs(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn is_wsl_env() -> bool {
    std::env::var_os("WSL_DISTRO_NAME").is_some()
        || Path::new("/proc/sys/fs/binfmt_misc/WSLInterop").exists()
}

pub fn is_wsl_windows_mount(path: &Path) -> bool {
    let Some(s) = path.to_str() else {
        return false;
    };
    let rest = match s.strip_prefix("/mnt/") {
        Some(r) => r,
        None => return false,
    };
    let mut bytes = rest.bytes();
    let Some(drive) = bytes.next() else {
        return false;
    };
    if !drive.is_ascii_alphabetic() {
        return false;
    }
    matches!(bytes.next(), None | Some(b'/'))
}

fn collect_exec_dirs(home: &str, extra_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();
    let skip_wsl_mnt = is_wsl_env()
        && std::env::var("ZSH_SUGGESTD_INDEX_WSL_WINDOWS")
            .ok()
            .as_deref()
            != Some("1");

    let mut add = |p: PathBuf| {
        if skip_wsl_mnt && is_wsl_windows_mount(&p) {
            return;
        }
        if seen.insert(p.clone()) {
            dirs.push(p);
        }
    };

    for p in extra_dirs {
        if !p.as_os_str().is_empty() {
            add(p.clone());
        }
    }

    if let Ok(path_var) = std::env::var("PATH") {
        for part in std::env::split_paths(&path_var) {
            if !part.as_os_str().is_empty() {
                add(part);
            }
        }
    }

    let mut extras = vec![
        format!("{home}/.local/bin"),
        format!("{home}/.cargo/bin"),
        format!("{home}/.nix-profile/bin"),
        format!("{home}/.local/share/flatpak/exports/bin"),
    ];
    if let Ok(hb) = std::env::var("HOMEBREW_PREFIX") {
        let hb = hb.trim_end_matches('/');
        if !hb.is_empty() {
            extras.push(format!("{hb}/bin"));
            extras.push(format!("{hb}/sbin"));
        }
    }
    if let Ok(prefix) = std::env::var("PREFIX") {
        let p = prefix.trim_end_matches('/');
        if !p.is_empty() {
            extras.push(format!("{p}/bin"));
        }
    }
    extras.extend([
        "/opt/homebrew/bin".to_string(),
        "/opt/homebrew/sbin".to_string(),
        "/home/linuxbrew/.linuxbrew/bin".to_string(),
        "/home/linuxbrew/.linuxbrew/sbin".to_string(),
        "/opt/local/bin".to_string(),
        "/opt/local/sbin".to_string(),
        "/run/current-system/sw/bin".to_string(),
        "/nix/var/nix/profiles/default/bin".to_string(),
        "/snap/bin".to_string(),
        "/var/lib/flatpak/exports/bin".to_string(),
        "/usr/local/sbin".to_string(),
        "/usr/local/bin".to_string(),
        "/usr/sbin".to_string(),
        "/usr/bin".to_string(),
        "/sbin".to_string(),
        "/bin".to_string(),
    ]);

    for extra in extras {
        add(PathBuf::from(extra));
    }

    dirs
}

fn collect_zsh_specs_in_dir(
    dir: &Path,
    recursive: bool,
    depth: usize,
    map: &mut HashMap<String, Vec<PathBuf>>,
) {
    if depth > 4 {
        return;
    }
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if recursive {
                collect_zsh_specs_in_dir(&path, true, depth + 1, map);
            }
            continue;
        }
        let fname = match path.file_name().and_then(|s| s.to_str()) {
            Some(s) => s,
            None => continue,
        };
        if !fname.starts_with('_') || fname.len() < 2 {
            continue;
        }
        let base_cmd = &fname[1..];
        let mut targets = HashSet::new();
        targets.insert(base_cmd.to_string());

        // Inspect first line for `#compdef ...`
        if let Ok(content) = fs::read_to_string(&path) {
            if let Some(first_line) = content.lines().next() {
                if let Some(rest) = first_line.strip_prefix("#compdef ") {
                    let mut skip_next = false;
                    let mut widget_mode = false;
                    for tok in rest.split_whitespace() {
                        if widget_mode {
                            break;
                        }
                        if skip_next {
                            skip_next = false;
                            continue;
                        }
                        match tok {
                            "-k" | "-K" => {
                                widget_mode = true;
                                continue;
                            }
                            "-p" | "-P" | "-T" => {
                                skip_next = true;
                                continue;
                            }
                            _ if tok.starts_with('-') => continue,
                            _ => {}
                        }
                        let cmd_name = tok.split('=').next().unwrap_or(tok);
                        if !cmd_name.is_empty()
                            && cmd_name
                                .chars()
                                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                        {
                            targets.insert(cmd_name.to_string());
                        }
                    }
                }
            }
        }

        for t in targets {
            let list = map.entry(t).or_default();
            if !list.contains(&path) {
                list.push(path.clone());
            }
        }
    }
}

fn scan_fish_specs(dir: &Path, map: &mut HashMap<String, PathBuf>) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if let Some(fname) = path.file_name().and_then(|s| s.to_str()) {
                if let Some(cmd) = fname.strip_suffix(".fish") {
                    map.entry(cmd.to_string()).or_insert(path);
                }
            }
        }
    }
}

fn scan_bash_specs(dir: &Path, map: &mut HashMap<String, PathBuf>) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if let Some(fname) = path.file_name().and_then(|s| s.to_str()) {
                map.entry(fname.to_string()).or_insert(path);
            }
        }
    }
}

pub fn parse_man_filename(fname: &str) -> Option<String> {
    if fname.is_empty()
        || fname == "."
        || fname == ".."
        || fname == ".DS_Store"
        || fname == "whatis"
        || fname == "mandoc.db"
    {
        return None;
    }
    let mut stripped = fname;
    for comp_ext in [".gz", ".zst", ".xz", ".bz2", ".lzma", ".Z"] {
        if let Some(s) = stripped.strip_suffix(comp_ext) {
            stripped = s;
            break;
        }
    }
    let name = match stripped.rsplit_once('.') {
        Some((left, sec)) if !left.is_empty() && sec.chars().next().is_some_and(|c| c.is_ascii_digit()) => left,
        _ => stripped,
    };
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

fn scan_man_dir(dir: &Path, set: &mut HashSet<String>) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            continue;
        }
        if let Some(fname) = path.file_name().and_then(|s| s.to_str()) {
            if let Some(name) = parse_man_filename(fname) {
                set.insert(name);
            }
        }
    }
}

fn is_user_or_admin_section(sec: &str) -> bool {
    let s = sec.trim().trim_start_matches('(').trim_end_matches(')');
    s.starts_with('1') || s.starts_with('8')
}

pub fn parse_apropos_output(txt: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in txt.lines() {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let desc = sanitize_field(right.trim());
        if desc.is_empty() {
            continue;
        }
        let left_trimmed = left.trim();
        // Linux man-db: `foo, bar (1) - desc` or macOS/BSD: `foo(1), bar(1) - desc`
        let trailing_sec = left_trimmed
            .rsplit_once('(')
            .and_then(|(_, r)| r.strip_suffix(')'));

        for raw_tok in left_trimmed.split(',') {
            let tok = raw_tok.trim();
            if tok.is_empty() {
                continue;
            }
            let (cmd_name, sec_opt) = if let Some((l, r)) = tok.rsplit_once('(') {
                if let Some(sec) = r.strip_suffix(')') {
                    (l.trim(), Some(sec))
                } else {
                    (tok, trailing_sec)
                }
            } else {
                (tok, trailing_sec)
            };
            if let Some(sec) = sec_opt {
                if !is_user_or_admin_section(sec) {
                    continue;
                }
            }
            if !cmd_name.is_empty() && !cmd_name.contains(char::is_whitespace) {
                map.entry(cmd_name.to_string()).or_insert_with(|| desc.clone());
            }
        }
    }
    map
}

pub(crate) fn find_system_bin(name: &str, fallbacks: &[&str]) -> Option<PathBuf> {
    for fb in fallbacks {
        let p = Path::new(fb);
        if p.is_file() {
            return Some(p.to_path_buf());
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

fn load_apropos_summaries() -> HashMap<String, String> {
    if let Some(apropos_bin) = find_system_bin(
        "apropos",
        &[
            "/usr/bin/apropos",
            "/usr/local/bin/apropos",
            "/opt/homebrew/bin/apropos",
        ],
    ) {
        // Linux man-db & mandoc support `-s 1,8`; macOS BSD apropos rejects `-s` and accepts `.`
        if let Some(txt) = run_cmd_bounded(&apropos_bin, &["-s", "1,8", "."], &[], 1200, 1_048_576)
        {
            let parsed = parse_apropos_output(&txt);
            if !parsed.is_empty() {
                return parsed;
            }
        }
        if let Some(txt) = run_cmd_bounded(&apropos_bin, &["."], &[], 1200, 1_048_576) {
            let parsed = parse_apropos_output(&txt);
            if !parsed.is_empty() {
                return parsed;
            }
        }
    }
    if let Some(man_bin) = find_system_bin(
        "man",
        &["/usr/bin/man", "/usr/local/bin/man", "/opt/homebrew/bin/man"],
    ) {
        if let Some(txt) = run_cmd_bounded(&man_bin, &["-k", "."], &[], 1200, 1_048_576) {
            return parse_apropos_output(&txt);
        }
    }
    HashMap::new()
}

fn collect_xdg_data_dirs() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(raw) = std::env::var("XDG_DATA_DIRS") {
        for part in raw.split(':') {
            let trimmed = part.trim().trim_end_matches('/');
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
        }
    }
    out
}

fn collect_zsh_comp_dirs(home: &str, extra_fpath: &[PathBuf]) -> Vec<(PathBuf, bool)> {
    let mut dirs: Vec<(PathBuf, bool)> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut push = |p: PathBuf, rec: bool| {
        if seen.insert(p.clone()) {
            dirs.push((p, rec));
        }
    };

    for p in extra_fpath {
        if !p.as_os_str().is_empty() {
            push(p.clone(), false);
        }
    }
    if let Ok(raw_fp) = std::env::var("ZSH_SUGGESTD_FPATH") {
        for part in raw_fp.split(':') {
            let trimmed = part.trim();
            if !trimmed.is_empty() {
                push(PathBuf::from(trimmed), false);
            }
        }
    }

    push(PathBuf::from("/usr/share/zsh/vendor-completions"), false);
    push(PathBuf::from("/usr/share/zsh/site-functions"), false);
    push(PathBuf::from("/usr/local/share/zsh/site-functions"), false);
    push(PathBuf::from("/usr/local/share/zsh-completions"), false);
    push(PathBuf::from("/opt/homebrew/share/zsh/site-functions"), false);
    push(PathBuf::from("/opt/homebrew/share/zsh-completions"), false);
    push(PathBuf::from("/home/linuxbrew/.linuxbrew/share/zsh/site-functions"), false);
    push(PathBuf::from("/home/linuxbrew/.linuxbrew/share/zsh-completions"), false);
    push(PathBuf::from("/opt/local/share/zsh/site-functions"), false);
    push(PathBuf::from("/opt/local/share/zsh-completions"), false);
    push(PathBuf::from("/run/current-system/sw/share/zsh/site-functions"), false);
    push(PathBuf::from("/run/current-system/sw/share/zsh/vendor-completions"), false);
    push(PathBuf::from(format!("{home}/.nix-profile/share/zsh/site-functions")), false);
    push(PathBuf::from(format!("{home}/.nix-profile/share/zsh/vendor-completions")), false);

    if let Ok(hb) = std::env::var("HOMEBREW_PREFIX") {
        let hb = hb.trim_end_matches('/');
        if !hb.is_empty() {
            push(PathBuf::from(format!("{hb}/share/zsh/site-functions")), false);
            push(PathBuf::from(format!("{hb}/share/zsh-completions")), false);
            push(PathBuf::from(format!("{hb}/share/zsh/functions")), true);
        }
    }
    if let Ok(prefix) = std::env::var("PREFIX") {
        let p = prefix.trim_end_matches('/');
        if !p.is_empty() {
            push(PathBuf::from(format!("{p}/share/zsh/site-functions")), false);
            push(PathBuf::from(format!("{p}/share/zsh/functions")), true);
        }
    }
    for base in collect_xdg_data_dirs() {
        push(PathBuf::from(format!("{base}/zsh/site-functions")), false);
        push(PathBuf::from(format!("{base}/zsh/vendor-completions")), false);
        push(PathBuf::from(format!("{base}/zsh-completions")), false);
    }

    let zsh_root = std::env::var("ZSH")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("{home}/.oh-my-zsh"));
    let zsh_custom = std::env::var("ZSH_CUSTOM")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("{zsh_root}/custom"));
    let xdg_data = std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("{home}/.local/share"));
    let zdotdir = std::env::var("ZDOTDIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| home.to_string());

    push(PathBuf::from(format!("{zsh_custom}/completions")), true);
    push(PathBuf::from(format!("{zsh_root}/completions")), true);
    push(PathBuf::from(format!("{xdg_data}/zsh/site-functions")), false);
    push(PathBuf::from(format!("{xdg_data}/zsh/completions")), true);
    push(PathBuf::from(format!("{xdg_data}/zinit/completions")), true);
    push(PathBuf::from(format!("{home}/.zinit/completions")), true);
    push(PathBuf::from(format!("{zdotdir}/.zprezto/modules/completion/external/src")), true);
    push(PathBuf::from(format!("{home}/.zprezto/modules/completion/external/src")), true);
    push(PathBuf::from(format!("{zdotdir}/.zim/modules/completion/src")), true);
    push(PathBuf::from(format!("{home}/.zim/modules/completion/src")), true);
    push(PathBuf::from(format!("{zdotdir}/.zfunc")), true);
    push(PathBuf::from(format!("{home}/.zfunc")), true);
    push(PathBuf::from(format!("{home}/.zsh/completions")), true);

    push(PathBuf::from("/usr/share/zsh/functions/Completion"), true);
    push(PathBuf::from("/usr/share/zsh/functions"), true);
    push(PathBuf::from("/opt/homebrew/share/zsh/functions"), true);
    push(PathBuf::from("/usr/local/share/zsh/functions"), true);

    // Versioned zsh completion dirs (macOS /usr/share/zsh/5.9/functions, Fedora, openSUSE)
    if let Ok(entries) = fs::read_dir("/usr/share/zsh") {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                let funcs = p.join("functions");
                if funcs.is_dir() {
                    push(funcs, true);
                }
            }
        }
    }

    dirs
}

fn collect_fish_comp_dirs(home: &str) -> Vec<PathBuf> {
    let xdg_cfg = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("{home}/.config"));
    let mut dirs = vec![
        PathBuf::from("/usr/share/fish/vendor_completions.d"),
        PathBuf::from("/usr/share/fish/completions"),
        PathBuf::from("/usr/local/share/fish/vendor_completions.d"),
        PathBuf::from("/usr/local/share/fish/completions"),
        PathBuf::from("/opt/homebrew/share/fish/vendor_completions.d"),
        PathBuf::from("/opt/homebrew/share/fish/completions"),
        PathBuf::from("/home/linuxbrew/.linuxbrew/share/fish/vendor_completions.d"),
        PathBuf::from("/home/linuxbrew/.linuxbrew/share/fish/completions"),
        PathBuf::from("/opt/local/share/fish/vendor_completions.d"),
        PathBuf::from("/opt/local/share/fish/completions"),
        PathBuf::from("/run/current-system/sw/share/fish/vendor_completions.d"),
        PathBuf::from("/run/current-system/sw/share/fish/completions"),
        PathBuf::from(format!("{home}/.nix-profile/share/fish/vendor_completions.d")),
        PathBuf::from(format!("{home}/.nix-profile/share/fish/completions")),
        PathBuf::from(format!("{xdg_cfg}/fish/completions")),
    ];
    for base in collect_xdg_data_dirs() {
        dirs.push(PathBuf::from(format!("{base}/fish/vendor_completions.d")));
        dirs.push(PathBuf::from(format!("{base}/fish/completions")));
    }
    if let Ok(hb) = std::env::var("HOMEBREW_PREFIX") {
        let hb = hb.trim_end_matches('/');
        if !hb.is_empty() {
            dirs.push(PathBuf::from(format!("{hb}/share/fish/vendor_completions.d")));
            dirs.push(PathBuf::from(format!("{hb}/share/fish/completions")));
        }
    }
    if let Ok(prefix) = std::env::var("PREFIX") {
        let p = prefix.trim_end_matches('/');
        if !p.is_empty() {
            dirs.push(PathBuf::from(format!("{p}/share/fish/vendor_completions.d")));
            dirs.push(PathBuf::from(format!("{p}/share/fish/completions")));
        }
    }
    dirs
}

fn collect_bash_comp_dirs(home: &str) -> Vec<PathBuf> {
    let xdg_data = std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("{home}/.local/share"));
    let mut dirs = vec![
        PathBuf::from("/usr/share/bash-completion/completions"),
        PathBuf::from("/usr/local/share/bash-completion/completions"),
        PathBuf::from("/opt/homebrew/share/bash-completion/completions"),
        PathBuf::from("/home/linuxbrew/.linuxbrew/share/bash-completion/completions"),
        PathBuf::from("/opt/local/share/bash-completion/completions"),
        PathBuf::from("/run/current-system/sw/share/bash-completion/completions"),
        PathBuf::from(format!("{home}/.nix-profile/share/bash-completion/completions")),
        PathBuf::from("/etc/bash_completion.d"),
        PathBuf::from("/usr/local/etc/bash_completion.d"),
        PathBuf::from("/opt/homebrew/etc/bash_completion.d"),
        PathBuf::from(format!("{xdg_data}/bash-completion/completions")),
    ];
    for base in collect_xdg_data_dirs() {
        dirs.push(PathBuf::from(format!("{base}/bash-completion/completions")));
    }
    if let Ok(hb) = std::env::var("HOMEBREW_PREFIX") {
        let hb = hb.trim_end_matches('/');
        if !hb.is_empty() {
            dirs.push(PathBuf::from(format!("{hb}/share/bash-completion/completions")));
            dirs.push(PathBuf::from(format!("{hb}/etc/bash_completion.d")));
        }
    }
    if let Ok(prefix) = std::env::var("PREFIX") {
        let p = prefix.trim_end_matches('/');
        if !p.is_empty() {
            dirs.push(PathBuf::from(format!("{p}/share/bash-completion/completions")));
        }
    }
    dirs
}

fn collect_man_dirs(home: &str) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();
    let mut add_base = |base: &str| {
        let b = base.trim_end_matches('/');
        if b.is_empty() {
            return;
        }
        for sec in ["man1", "man8"] {
            let p = PathBuf::from(format!("{b}/{sec}"));
            if seen.insert(p.clone()) {
                dirs.push(p);
            }
        }
    };
    add_base("/usr/share/man");
    add_base("/usr/local/share/man");
    add_base("/opt/homebrew/share/man");
    add_base("/home/linuxbrew/.linuxbrew/share/man");
    add_base("/opt/local/share/man");
    add_base("/run/current-system/sw/share/man");
    add_base(&format!("{home}/.nix-profile/share/man"));
    for base in collect_xdg_data_dirs() {
        add_base(&format!("{base}/man"));
    }
    if let Ok(hb) = std::env::var("HOMEBREW_PREFIX") {
        let hb = hb.trim_end_matches('/');
        if !hb.is_empty() {
            add_base(&format!("{hb}/share/man"));
        }
    }
    if let Ok(prefix) = std::env::var("PREFIX") {
        let p = prefix.trim_end_matches('/');
        if !p.is_empty() {
            add_base(&format!("{p}/share/man"));
        }
    }
    if let Ok(mp) = std::env::var("MANPATH") {
        for part in std::env::split_paths(&mp) {
            if let Some(s) = part.to_str() {
                add_base(s);
            }
        }
    }
    dirs
}

impl CommandIndex {
    #[allow(dead_code)]
    pub fn build() -> Self {
        Self::build_with_extras(&[], &[])
    }

    pub fn build_with_extras(extra_exec_dirs: &[PathBuf], extra_fpath_dirs: &[PathBuf]) -> Self {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
        let mut zsh_specs: HashMap<String, Vec<PathBuf>> = HashMap::new();
        let mut fish_specs: HashMap<String, PathBuf> = HashMap::new();
        let mut bash_specs: HashMap<String, PathBuf> = HashMap::new();
        let mut man_pages: HashSet<String> = HashSet::new();
        let apropos_map = load_apropos_summaries();

        for (d, rec) in collect_zsh_comp_dirs(&home, extra_fpath_dirs) {
            collect_zsh_specs_in_dir(&d, rec, 0, &mut zsh_specs);
        }
        for d in collect_fish_comp_dirs(&home) {
            scan_fish_specs(&d, &mut fish_specs);
        }
        for d in collect_bash_comp_dirs(&home) {
            scan_bash_specs(&d, &mut bash_specs);
        }
        for d in collect_man_dirs(&home) {
            scan_man_dir(&d, &mut man_pages);
        }

        let mut commands: HashMap<String, CommandMeta> = HashMap::new();

        for b in ZSH_BUILTINS {
            let has_spec = zsh_specs.contains_key(*b)
                || fish_specs.contains_key(*b)
                || bash_specs.contains_key(*b);
            let has_man = man_pages.contains(*b);
            let summary = curated_description(b)
                .map(|s| s.to_string())
                .or_else(|| apropos_map.get(*b).cloned())
                .unwrap_or_else(|| "Zsh builtin command".to_string());
            let (category, is_curated) = classify_command(b, &summary, true);
            let accepts_stdin = accepts_pipe_stdin(b, &summary);
            commands.insert(
                (*b).to_string(),
                CommandMeta {
                    path: None,
                    mtime: 0,
                    is_builtin: true,
                    has_spec,
                    has_man,
                    source_desc: "zsh builtin".to_string(),
                    category,
                    is_curated,
                    accepts_stdin,
                    summary,
                },
            );
        }

        for dir in collect_exec_dirs(&home, extra_exec_dirs) {
            let entries = match fs::read_dir(&dir) {
                Ok(e) => e,
                Err(_) => continue,
            };
            let dir_str = dir.to_string_lossy().to_string();
            for entry in entries.flatten() {
                let path = entry.path();
                let meta = match fs::metadata(&path) {
                    Ok(m) => m,
                    Err(_) => continue,
                };
                if meta.is_dir() {
                    continue;
                }
                let mode = meta.permissions().mode();
                if (mode & 0o111) == 0 {
                    continue;
                }
                let name = match path.file_name().and_then(|s| s.to_str()) {
                    Some(s) if !s.is_empty() => s.to_string(),
                    _ => continue,
                };
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let has_spec = zsh_specs.contains_key(&name)
                    || fish_specs.contains_key(&name)
                    || bash_specs.contains_key(&name);
                let has_man = man_pages.contains(&name);
                let summary = curated_description(&name)
                    .map(|s| s.to_string())
                    .or_else(|| apropos_map.get(&name).cloned())
                    .unwrap_or_default();
                let (category, is_curated) = classify_command(&name, &summary, false);
                let accepts_stdin = accepts_pipe_stdin(&name, &summary);

                commands.entry(name).or_insert(CommandMeta {
                    path: Some(path),
                    mtime,
                    is_builtin: false,
                    has_spec,
                    has_man,
                    source_desc: dir_str.clone(),
                    category,
                    is_curated,
                    accepts_stdin,
                    summary,
                });
            }
        }

        Self {
            commands,
            zsh_specs,
            fish_specs,
            bash_specs,
            man_pages,
        }
    }

    pub fn is_known_command(&self, name: &str) -> bool {
        self.commands.contains_key(name)
    }

    #[allow(dead_code)]
    pub fn binary_mtime(&self, cmd: &str) -> u64 {
        self.commands.get(cmd).map(|m| m.mtime).unwrap_or(0)
    }

    pub fn match_commands(&self, prefix: &str, limit: usize) -> Vec<QueryItem> {
        if prefix.is_empty() {
            return Vec::new();
        }
        let mut matches: Vec<(&String, &CommandMeta)> = self
            .commands
            .iter()
            .filter(|(k, _)| k.starts_with(prefix))
            .collect();

        matches.sort_by(|(a_name, a_meta), (b_name, b_meta)| {
            let a_exact = *a_name == prefix;
            let b_exact = *b_name == prefix;
            b_exact
                .cmp(&a_exact)
                .then_with(|| b_meta.is_builtin.cmp(&a_meta.is_builtin))
                .then_with(|| b_meta.has_spec.cmp(&a_meta.has_spec))
                .then_with(|| b_meta.has_man.cmp(&a_meta.has_man))
                .then_with(|| {
                    let a_nodash = !a_name.contains('-');
                    let b_nodash = !b_name.contains('-');
                    b_nodash.cmp(&a_nodash)
                })
                .then_with(|| a_name.len().cmp(&b_name.len()))
                .then_with(|| a_name.cmp(b_name))
        });

        matches.truncate(limit);
        matches
            .into_iter()
            .map(|(name, meta)| QueryItem {
                insert: name.clone(),
                label: name.clone(),
                kind: CandidateKind::Command,
                desc: if !meta.summary.is_empty() {
                    meta.summary.clone()
                } else {
                    meta.source_desc.clone()
                },
            })
            .collect()
    }

    pub fn menu_commands(&self, category: &str, pipe_only: bool) -> Vec<(&String, &CommandMeta)> {
        let want_all = category.is_empty() || category.eq_ignore_ascii_case("All");
        let want_essentials =
            category.eq_ignore_ascii_case("★ Essentials") || category.eq_ignore_ascii_case("Essentials");

        let mut list: Vec<(&String, &CommandMeta)> = self
            .commands
            .iter()
            .filter(|(name, meta)| {
                // Exclude flag-like tokens and test bracket builtins from the command menu
                !name.starts_with('-')
                    && name.as_str() != "["
                    && name.as_str() != "[["
                    && (!pipe_only || meta.accepts_stdin)
                    && if want_essentials {
                        essential_rank(name, pipe_only).is_some()
                    } else {
                        want_all || meta.category.eq_ignore_ascii_case(category)
                    }
            })
            .collect();

        list.sort_by(|(a_name, a_meta), (b_name, b_meta)| {
            let a_rank = essential_rank(a_name, pipe_only).unwrap_or(usize::MAX);
            let b_rank = essential_rank(b_name, pipe_only).unwrap_or(usize::MAX);
            let a_desc = !a_meta.summary.is_empty();
            let b_desc = !b_meta.summary.is_empty();
            let a_clean = !a_name.contains("linux-gnu") && !a_name.starts_with("x86_64-");
            let b_clean = !b_name.contains("linux-gnu") && !b_name.starts_with("x86_64-");
            a_rank
                .cmp(&b_rank)
                .then_with(|| b_meta.is_curated.cmp(&a_meta.is_curated))
                .then_with(|| b_meta.has_spec.cmp(&a_meta.has_spec))
                .then_with(|| b_desc.cmp(&a_desc))
                .then_with(|| b_clean.cmp(&a_clean))
                .then_with(|| a_name.cmp(b_name))
        });

        list
    }

    pub fn category_counts(&self, pipe_only: bool) -> Vec<(&'static str, usize)> {
        let mut counts: HashMap<&'static str, usize> = HashMap::new();
        let mut total = 0usize;
        let mut essentials = 0usize;
        for (name, meta) in &self.commands {
            if name.starts_with('-') || name == "[" || name == "[[" {
                continue;
            }
            if pipe_only && !meta.accepts_stdin {
                continue;
            }
            total += 1;
            if essential_rank(name, pipe_only).is_some() {
                essentials += 1;
            }
            if meta.category != "All" {
                *counts.entry(meta.category).or_insert(0) += 1;
            }
        }
        let recipe_cnt = if pipe_only {
            PIPE_RECIPES.len()
        } else {
            RECIPES.len()
        };
        CATEGORIES
            .iter()
            .map(|&cat| {
                if cat == "★ Essentials" {
                    (cat, essentials)
                } else if cat == "✦ Recipes" {
                    (cat, recipe_cnt)
                } else if cat == "All" {
                    (cat, total)
                } else {
                    (cat, *counts.get(cat).unwrap_or(&0))
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_man_filename_cross_distro() {
        assert_eq!(parse_man_filename("ls.1.gz").as_deref(), Some("ls"));
        assert_eq!(parse_man_filename("pacman.8.zst").as_deref(), Some("pacman"));
        assert_eq!(parse_man_filename("systemctl.1.xz").as_deref(), Some("systemctl"));
        assert_eq!(parse_man_filename("tar.1.bz2").as_deref(), Some("tar"));
        assert_eq!(parse_man_filename("open.1").as_deref(), Some("open"));
        assert_eq!(parse_man_filename("[.1.gz").as_deref(), Some("["));
        assert_eq!(parse_man_filename("g++.1.zst").as_deref(), Some("g++"));
        assert_eq!(parse_man_filename(".DS_Store"), None);
    }

    #[test]
    fn test_parse_apropos_linux_and_macos_formats() {
        let sample = "\
ls (1)               - list directory contents\n\
ip, ip-addr (8)      - show / manipulate routing\n\
strlen (3)           - calculate the length of a string\n\
brew(1)              - The Missing Package Manager for macOS\n\
diskutil(8), pdisk(8) - modify, verify and repair local disks\n\
printf(3)            - formatted output conversion\n";
        let parsed = parse_apropos_output(sample);
        assert_eq!(parsed.get("ls").map(String::as_str), Some("list directory contents"));
        assert_eq!(parsed.get("ip").map(String::as_str), Some("show / manipulate routing"));
        assert_eq!(parsed.get("ip-addr").map(String::as_str), Some("show / manipulate routing"));
        assert_eq!(parsed.get("brew").map(String::as_str), Some("The Missing Package Manager for macOS"));
        assert_eq!(parsed.get("diskutil").map(String::as_str), Some("modify, verify and repair local disks"));
        assert_eq!(parsed.get("pdisk").map(String::as_str), Some("modify, verify and repair local disks"));
        assert!(!parsed.contains_key("strlen"));
        assert!(!parsed.contains_key("printf"));
    }
}
