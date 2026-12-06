use crate::tui::state::shell_quote_arg;

#[derive(Clone, Copy)]
pub enum StepKind {
    Choices(&'static [(&'static str, &'static str)]),
    LocalFiles {
        exts: &'static [&'static str],
    },
    DaemonTargets {
        cmd: &'static str,
        subcmd: &'static str,
    },
    FreeText {
        placeholder: &'static str,
        default: &'static str,
    },
}

#[derive(Clone, Copy)]
pub struct WalkthroughStep {
    pub question: &'static str,
    pub kind: StepKind,
    pub skip_if: Option<fn(&[String]) -> bool>,
}

pub struct Walkthrough {
    #[cfg_attr(not(test), allow(dead_code))]
    pub id: &'static str,
    pub title: &'static str,
    pub preview_cmd: &'static str,
    pub keywords: &'static str,
    pub steps: &'static [WalkthroughStep],
    pub build: fn(&[String]) -> String,
}

fn is_stop_word(w: &str) -> bool {
    matches!(
        w,
        "a" | "an"
            | "the"
            | "to"
            | "in"
            | "on"
            | "of"
            | "for"
            | "from"
            | "into"
            | "with"
            | "my"
            | "me"
            | "i"
            | "want"
            | "how"
            | "please"
            | "is"
            | "are"
            | "do"
    )
}

fn is_subseq(needle: &str, hay: &str) -> bool {
    let mut nc = needle.chars();
    let Some(mut cur) = nc.next() else {
        return true;
    };
    for hc in hay.chars() {
        if hc == cur {
            if let Some(next) = nc.next() {
                cur = next;
            } else {
                return true;
            }
        }
    }
    false
}

fn edit_distance_le_one(a: &str, b: &str) -> bool {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let la = ac.len();
    let lb = bc.len();
    if la.abs_diff(lb) > 1 {
        return false;
    }
    if la == lb {
        let mut diff = 0usize;
        for i in 0..la {
            if ac[i] != bc[i] {
                diff += 1;
                if diff > 1 {
                    return false;
                }
            }
        }
        return true;
    }
    // Single insertion/deletion
    let (shorter, longer) = if la < lb { (&ac, &bc) } else { (&bc, &ac) };
    let mut i = 0usize;
    let mut j = 0usize;
    let mut skipped = false;
    while i < shorter.len() && j < longer.len() {
        if shorter[i] == longer[j] {
            i += 1;
            j += 1;
        } else if !skipped {
            skipped = true;
            j += 1;
        } else {
            return false;
        }
    }
    true
}

fn token_match_penalty(qtok: &str, target_words: &[&str], full_lower: &str) -> Option<u32> {
    if full_lower.contains(qtok) {
        if target_words.contains(&qtok) {
            return Some(0);
        }
        if target_words.iter().any(|w| w.starts_with(qtok)) {
            return Some(2);
        }
        return Some(5);
    }
    if qtok.len() >= 3 {
        for &w in target_words {
            if w.len() >= qtok.len() && is_subseq(qtok, w) {
                return Some(12);
            }
            if qtok.len() >= 3 && edit_distance_le_one(qtok, w) {
                return Some(14);
            }
        }
    }
    None
}

/// Lower score = better match. Supports typos (`unzp`, `fnd big fil`, `comprss`) and plain-English goals.
pub fn fuzzy_match_score(query: &str, primary: &str, desc: &str, keywords: &str) -> Option<u32> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Some(0);
    }

    let prim_l = primary.to_ascii_lowercase();
    if prim_l == q {
        return Some(0);
    }
    if prim_l.starts_with(&q) {
        return Some(8);
    }

    let desc_l = desc.to_ascii_lowercase();
    let kw_l = keywords.to_ascii_lowercase();
    let full = format!("{prim_l} {desc_l} {kw_l}");

    let raw_words: Vec<&str> = q.split_whitespace().collect();
    let filtered: Vec<&str> = raw_words
        .iter()
        .copied()
        .filter(|w| !is_stop_word(w))
        .collect();
    let q_words = if filtered.is_empty() {
        &raw_words[..]
    } else {
        &filtered[..]
    };

    let target_words: Vec<&str> = full
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
        .filter(|w| !w.is_empty())
        .collect();

    let mut total = 20u32;
    for &qw in q_words {
        let pen = token_match_penalty(qw, &target_words, &full)?;
        total += pen;
        if prim_l.contains(qw) {
            total = total.saturating_sub(2);
        }
    }
    Some(total)
}

fn clean_answer(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string()
}

fn non_empty_or(s: &str, default: &str) -> String {
    let cleaned = clean_answer(s);
    if cleaned.is_empty() {
        default.to_string()
    } else {
        cleaned
    }
}

fn safe_path_arg(raw: &str, default: &str) -> String {
    let val = non_empty_or(raw, default);
    if val.starts_with('-') {
        format!("./{val}")
    } else {
        val
    }
}

fn safe_find_dir(raw: &str) -> String {
    let val = non_empty_or(raw, ".");
    if val.starts_with('-') || matches!(val.as_str(), "!" | "(" | ")") {
        format!("./{val}")
    } else {
        val
    }
}

fn safe_scp_local(raw: &str) -> String {
    let val = non_empty_or(raw, "file");
    if val.starts_with('-') {
        return format!("./{val}");
    }
    let has_safe_prefix = val.starts_with('/')
        || val.starts_with("./")
        || val.starts_with("../")
        || val.starts_with("~/");
    if !has_safe_prefix && val.split('/').next().is_some_and(|seg| seg.contains(':')) {
        format!("./{val}")
    } else {
        val
    }
}

fn strip_leading_dashes(raw: &str, default: &str) -> String {
    let cleaned = clean_answer(raw);
    let trimmed = cleaned.trim_start_matches('-').trim();
    if trimmed.is_empty() {
        default.to_string()
    } else {
        trimmed.to_string()
    }
}

fn parse_valid_port(raw: &str) -> Option<u16> {
    let cleaned = clean_answer(raw);
    if cleaned.is_empty() || !cleaned.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    cleaned.parse::<u16>().ok().filter(|&p| p > 0)
}

fn ensure_glob(pat: &str) -> String {
    let t = clean_answer(pat);
    if t.is_empty() {
        return "*".to_string();
    }
    if t.contains('*') || t.contains('?') {
        t
    } else {
        format!("*{t}*")
    }
}

fn build_find_name(ans: &[String]) -> String {
    let dir = ans.first().map(|s| safe_find_dir(s)).unwrap_or_else(|| ".".into());
    let pat = ans.get(1).map(|s| ensure_glob(s)).unwrap_or_else(|| "*".into());
    format!("find {} -iname {}", shell_quote_arg(&dir), shell_quote_arg(&pat))
}

fn is_valid_find_size(s: &str) -> bool {
    let rest = s.strip_prefix(['+', '-']).unwrap_or(s);
    if rest.is_empty() {
        return false;
    }
    let digits = match rest.as_bytes().last() {
        Some(b'c' | b'k' | b'M' | b'G' | b'b' | b'w') => &rest[..rest.len() - 1],
        _ => rest,
    };
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

fn build_find_large(ans: &[String]) -> String {
    let dir = ans.first().map(|s| safe_find_dir(s)).unwrap_or_else(|| ".".into());
    let raw_sz = ans.get(1).map(|s| clean_answer(s)).unwrap_or_else(|| "+10M".into());
    let sz = if is_valid_find_size(&raw_sz) {
        raw_sz
    } else {
        "+10M".to_string()
    };
    format!("find {} -type f -size {}", shell_quote_arg(&dir), shell_quote_arg(&sz))
}

pub fn build_search_text_for(use_rg: bool, ans: &[String]) -> String {
    let pat = ans
        .first()
        .map(|s| non_empty_or(s, "TODO"))
        .unwrap_or_else(|| "TODO".into());
    let target = ans
        .get(1)
        .map(|s| safe_path_arg(s, "."))
        .unwrap_or_else(|| ".".into());
    let raw_mode = ans.get(2).map(|s| clean_answer(s)).unwrap_or_default();
    let mode = match raw_mode.as_str() {
        "-l" | "-n" | "-i" => raw_mode.as_str(),
        _ => "-i",
    };
    if use_rg {
        format!(
            "rg {mode} -- {} {}",
            shell_quote_arg(&pat),
            shell_quote_arg(&target)
        )
    } else {
        let grep_flag = match mode {
            "-l" => "-rl",
            "-n" => "-rn",
            _ => "-ri",
        };
        format!(
            "grep {grep_flag} -- {} {}",
            shell_quote_arg(&pat),
            shell_quote_arg(&target)
        )
    }
}

fn build_search_text(ans: &[String]) -> String {
    build_search_text_for(has_bin("rg"), ans)
}

pub fn build_extract_for(is_macos: bool, has_zstd: bool, ans: &[String]) -> String {
    let file = ans
        .first()
        .map(|s| safe_path_arg(s, "archive.tar.gz"))
        .unwrap_or_else(|| "archive.tar.gz".into());
    let q = shell_quote_arg(&file);
    let fl = file.to_ascii_lowercase();
    if fl.ends_with(".zip") {
        format!("unzip {q}")
    } else if fl.ends_with(".tar.gz") || fl.ends_with(".tgz") {
        format!("tar -xzvf {q}")
    } else if fl.ends_with(".tar.xz") || fl.ends_with(".txz") {
        format!("tar -xJvf {q}")
    } else if fl.ends_with(".tar.zst") || fl.ends_with(".tzst") {
        if is_macos {
            if has_zstd {
                format!("zstd -dc {q} | tar -xvf -")
            } else {
                format!("tar -xvf {q}")
            }
        } else {
            format!("tar --zstd -xvf {q}")
        }
    } else if fl.ends_with(".tar.bz2") || fl.ends_with(".tbz2") {
        format!("tar -xjvf {q}")
    } else if fl.ends_with(".7z") {
        format!("7z x {q}")
    } else if fl.ends_with(".gz") {
        format!("gunzip {q}")
    } else {
        format!("tar -xvf {q}")
    }
}

fn build_extract(ans: &[String]) -> String {
    build_extract_for(cfg!(target_os = "macos"), has_bin("zstd"), ans)
}

fn build_compress(ans: &[String]) -> String {
    let raw = ans
        .first()
        .map(|s| clean_answer(s))
        .unwrap_or_else(|| "folder".into());
    let src_trimmed = if raw == "/" {
        "/".to_string()
    } else {
        let t = raw.trim_end_matches('/');
        if t.is_empty() {
            if raw.starts_with('/') {
                "/".to_string()
            } else {
                "folder".to_string()
            }
        } else {
            t.to_string()
        }
    };
    let src = safe_path_arg(&src_trimmed, "folder");
    let fmt = ans.get(1).map(|s| clean_answer(s)).unwrap_or_default();
    let base = src_trimmed.rsplit('/').next().unwrap_or("archive");
    let base_clean = if base.is_empty() || base == "." || base == ".." || base.starts_with('-') {
        "archive"
    } else {
        base
    };
    if fmt == "zip" {
        let out = format!("{base_clean}.zip");
        format!("zip -r {} {}", shell_quote_arg(&out), shell_quote_arg(&src))
    } else {
        let out = format!("{base_clean}.tar.gz");
        format!("tar -czvf {} {}", shell_quote_arg(&out), shell_quote_arg(&src))
    }
}

fn build_copy(ans: &[String]) -> String {
    let src = ans
        .first()
        .map(|s| safe_path_arg(s, "file"))
        .unwrap_or_else(|| "file".into());
    let dst = ans
        .get(1)
        .map(|s| safe_path_arg(s, "./copy"))
        .unwrap_or_else(|| "./copy".into());
    format!("cp -Rv -- {} {}", shell_quote_arg(&src), shell_quote_arg(&dst))
}

fn build_move(ans: &[String]) -> String {
    let src = ans
        .first()
        .map(|s| safe_path_arg(s, "file"))
        .unwrap_or_else(|| "file".into());
    let dst = ans
        .get(1)
        .map(|s| safe_path_arg(s, "."))
        .unwrap_or_else(|| ".".into());
    format!("mv -iv -- {} {}", shell_quote_arg(&src), shell_quote_arg(&dst))
}

fn build_delete(ans: &[String]) -> String {
    let target = ans
        .first()
        .map(|s| safe_path_arg(s, "file"))
        .unwrap_or_else(|| "file".into());
    let raw_flag = ans.get(1).map(|s| clean_answer(s)).unwrap_or_default();
    let flag = match raw_flag.as_str() {
        "-iv" | "-rvi" | "-rf" => raw_flag.as_str(),
        _ => "-iv",
    };
    format!("rm {flag} -- {}", shell_quote_arg(&target))
}

fn build_download(ans: &[String]) -> String {
    let url = ans
        .first()
        .map(|s| non_empty_or(s, "https://example.com"))
        .unwrap_or_else(|| "https://example.com".into());
    format!("curl -LO -- {}", shell_quote_arg(&url))
}

pub fn build_http_api_for(has_jq: bool, has_python3: bool, ans: &[String]) -> String {
    let raw_method = ans
        .first()
        .map(|s| clean_answer(s).to_ascii_uppercase())
        .unwrap_or_default();
    let method = match raw_method.as_str() {
        "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "HEAD" | "OPTIONS" => raw_method.as_str(),
        _ => "GET",
    };
    let url = ans
        .get(1)
        .map(|s| non_empty_or(s, "http://localhost:3000"))
        .unwrap_or_else(|| "http://localhost:3000".into());
    let raw_fmt = ans.get(2).map(|s| clean_answer(s)).unwrap_or_else(|| "jq".into());
    let qurl = shell_quote_arg(&url);
    if raw_fmt == "jq" {
        if has_jq {
            format!("curl -sX {method} -- {qurl} | jq .")
        } else if has_python3 {
            format!("curl -sX {method} -- {qurl} | python3 -m json.tool")
        } else {
            format!("curl -iX {method} -- {qurl}")
        }
    } else {
        format!("curl -iX {method} -- {qurl}")
    }
}

fn build_http_api(ans: &[String]) -> String {
    build_http_api_for(has_bin("jq"), has_bin("python3"), ans)
}

fn skip_port_action(ans: &[String]) -> bool {
    ans.first().map(|s| clean_answer(s)).as_deref() == Some("all")
}

fn has_bin(name: &str) -> bool {
    let Ok(path) = std::env::var("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| dir.join(name).is_file())
}

fn has_brew_bin() -> bool {
    has_bin("brew")
        || std::path::Path::new("/opt/homebrew/bin/brew").is_file()
        || std::path::Path::new("/usr/local/bin/brew").is_file()
}

pub fn detect_priv_prefix() -> &'static str {
    if has_bin("sudo") {
        "sudo "
    } else if has_bin("doas") {
        "doas "
    } else {
        ""
    }
}

fn apply_priv_prefix(cmd: String, priv_prefix: &str) -> String {
    if priv_prefix == "sudo " {
        cmd
    } else {
        cmd.replace("sudo ", priv_prefix)
    }
}

#[allow(dead_code)]
pub fn build_port_tool_for(has_lsof: bool, has_ss: bool, has_fuser: bool, ans: &[String]) -> String {
    build_port_tool_ext(has_lsof, has_ss, has_fuser, false, false, ans)
}

pub fn build_port_tool_ext(
    has_lsof: bool,
    has_ss: bool,
    has_fuser: bool,
    has_sockstat: bool,
    has_netstat: bool,
    ans: &[String],
) -> String {
    let raw_port = ans.first().map(|s| clean_answer(s)).unwrap_or_default();
    let all_ports_cmd = || {
        if has_ss {
            "ss -tulpn".to_string()
        } else if has_lsof {
            "lsof -iTCP -sTCP:LISTEN -P -n".to_string()
        } else if has_sockstat {
            "sockstat -l46".to_string()
        } else if has_netstat {
            "netstat -an".to_string()
        } else {
            "lsof -iTCP -sTCP:LISTEN -P -n".to_string()
        }
    };
    if raw_port == "all" || raw_port.is_empty() {
        return all_ports_cmd();
    }
    let Some(port_num) = parse_valid_port(&raw_port) else {
        return all_ports_cmd();
    };
    let raw_act = ans.get(1).map(|s| clean_answer(s)).unwrap_or_default();
    if raw_act == "kill" {
        if has_lsof {
            format!("lsof -t -iTCP:{port_num} -sTCP:LISTEN | while read -r pid; do kill \"$pid\"; done")
        } else if has_fuser {
            format!("fuser -k {port_num}/tcp")
        } else {
            format!("lsof -t -iTCP:{port_num} -sTCP:LISTEN | while read -r pid; do kill \"$pid\"; done")
        }
    } else if has_lsof {
        format!("lsof -i :{port_num} -P -n")
    } else if has_ss {
        format!("ss -tulpn 'sport = :{port_num}'")
    } else if has_sockstat {
        format!("sockstat -l46 -P tcp -p {port_num}")
    } else if has_netstat {
        format!("netstat -an | grep -w {port_num}")
    } else {
        format!("lsof -i :{port_num} -P -n")
    }
}

fn build_port_tool(ans: &[String]) -> String {
    build_port_tool_ext(
        has_bin("lsof"),
        has_bin("ss"),
        has_bin("fuser"),
        has_bin("sockstat"),
        has_bin("netstat"),
        ans,
    )
}

fn build_kill_app(ans: &[String]) -> String {
    let app = ans
        .first()
        .map(|s| non_empty_or(s, "app"))
        .unwrap_or_else(|| "app".into());
    let sig = ans.get(1).map(|s| clean_answer(s)).unwrap_or_default();
    if sig == "-9" {
        format!("pkill -9 -f -- {}", shell_quote_arg(&app))
    } else {
        format!("pkill -f -- {}", shell_quote_arg(&app))
    }
}

#[allow(dead_code)]
pub fn build_service_for(
    has_systemctl: bool,
    has_brew: bool,
    has_rc_service: bool,
    is_macos: bool,
    ans: &[String],
) -> String {
    build_service_ext(has_systemctl, has_brew, has_rc_service, false, false, is_macos, ans)
}

pub fn build_service_ext(
    has_systemctl: bool,
    has_brew: bool,
    has_rc_service: bool,
    has_service: bool,
    has_sv: bool,
    is_macos: bool,
    ans: &[String],
) -> String {
    let raw_act = ans.first().map(|s| clean_answer(s)).unwrap_or_default();
    let act = match raw_act.as_str() {
        "status" | "restart" | "start" | "stop" | "logs" => raw_act.as_str(),
        _ => "status",
    };
    let svc = ans
        .get(1)
        .map(|s| strip_leading_dashes(s, "ssh"))
        .unwrap_or_else(|| "ssh".into());
    let q = shell_quote_arg(&svc);
    if has_systemctl {
        return match act {
            "logs" => format!("journalctl -xeu {q}"),
            "status" => format!("systemctl status -- {q}"),
            _ => format!("sudo systemctl {act} -- {q}"),
        };
    }
    if has_brew {
        return match act {
            "logs" => format!("brew services info {q}"),
            _ => format!("brew services {act} {q}"),
        };
    }
    if has_rc_service {
        return match act {
            "logs" => "tail -n 50 /var/log/messages".to_string(),
            _ => format!("sudo rc-service {q} {act}"),
        };
    }
    if has_sv {
        return match act {
            "logs" => "tail -n 50 /var/log/messages".to_string(),
            _ => format!("sudo sv {act} {q}"),
        };
    }
    if has_service {
        return match act {
            "logs" => "tail -n 50 /var/log/messages".to_string(),
            _ => format!("sudo service {q} {act}"),
        };
    }
    if is_macos {
        return match act {
            "logs" => format!("log show --last 30m --process {q} --style compact"),
            _ => format!("launchctl list | grep -i -- {q}"),
        };
    }
    match act {
        "logs" => format!("journalctl -xeu {q}"),
        "status" => format!("systemctl status -- {q}"),
        _ => format!("sudo systemctl {act} -- {q}"),
    }
}

fn build_service(ans: &[String]) -> String {
    let cmd = build_service_ext(
        has_bin("systemctl"),
        has_brew_bin(),
        has_bin("rc-service"),
        has_bin("service"),
        has_bin("sv"),
        cfg!(target_os = "macos"),
        ans,
    );
    apply_priv_prefix(cmd, detect_priv_prefix())
}

pub fn build_logs_for(has_journalctl: bool, is_macos: bool, ans: &[String]) -> String {
    let svc = ans
        .first()
        .map(|s| strip_leading_dashes(s, ""))
        .unwrap_or_default();
    let raw_opt = ans.get(1).map(|s| clean_answer(s)).unwrap_or_default();
    let opt = match raw_opt.as_str() {
        "-n 50" | "-f" | "-xe" => raw_opt.as_str(),
        _ => "-n 50",
    };
    if !has_journalctl && is_macos {
        return match opt {
            "-f" => {
                if svc.is_empty() {
                    "log stream --style compact".to_string()
                } else {
                    format!("log stream --process {} --style compact", shell_quote_arg(&svc))
                }
            }
            "-xe" => {
                if svc.is_empty() {
                    "log show --last 30m --predicate 'messageType >= 16' --style compact".to_string()
                } else {
                    format!("log show --last 30m --process {} --style compact", shell_quote_arg(&svc))
                }
            }
            _ => {
                if svc.is_empty() {
                    "log show --last 10m --style compact".to_string()
                } else {
                    format!("log show --last 30m --process {} --style compact", shell_quote_arg(&svc))
                }
            }
        };
    }
    if svc.is_empty() {
        format!("journalctl {opt}")
    } else {
        format!("journalctl -u {} {opt}", shell_quote_arg(&svc))
    }
}

fn build_logs(ans: &[String]) -> String {
    build_logs_for(has_bin("journalctl"), cfg!(target_os = "macos"), ans)
}

fn build_ssh(ans: &[String]) -> String {
    let host = ans
        .first()
        .map(|s| non_empty_or(s, "server"))
        .unwrap_or_else(|| "server".into());
    if host.starts_with('-') {
        format!("ssh -- {}", shell_quote_arg(&host))
    } else {
        format!("ssh {}", shell_quote_arg(&host))
    }
}

fn build_scp(ans: &[String]) -> String {
    let file = ans
        .first()
        .map(|s| safe_scp_local(s))
        .unwrap_or_else(|| "file".into());
    let host = ans
        .get(1)
        .map(|s| non_empty_or(s, "server"))
        .unwrap_or_else(|| "server".into());
    let dest = ans
        .get(2)
        .map(|s| non_empty_or(s, "~/"))
        .unwrap_or_else(|| "~/".into());
    let remote = format!("{host}:{dest}");
    format!(
        "scp -- {} {}",
        shell_quote_arg(&file),
        shell_quote_arg(&remote)
    )
}

fn skip_pkg_name(ans: &[String]) -> bool {
    ans.first().map(|s| clean_answer(s)).as_deref() == Some("upgrade")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PkgMgr {
    Apt,
    Pacman,
    Dnf,
    Brew,
    Zypper,
    Apk,
    FreeBsdPkg,
    Xbps,
    Emerge,
    Nix,
    Port,
}

pub fn detect_pkg_mgr() -> PkgMgr {
    if has_bin("apt") {
        PkgMgr::Apt
    } else if has_bin("pacman") {
        PkgMgr::Pacman
    } else if has_bin("dnf") {
        PkgMgr::Dnf
    } else if has_brew_bin() {
        PkgMgr::Brew
    } else if has_bin("zypper") {
        PkgMgr::Zypper
    } else if has_bin("apk") {
        PkgMgr::Apk
    } else if has_bin("xbps-install") {
        PkgMgr::Xbps
    } else if has_bin("emerge") {
        PkgMgr::Emerge
    } else if cfg!(target_os = "freebsd") || has_bin("pkg") {
        PkgMgr::FreeBsdPkg
    } else if has_bin("nix") {
        PkgMgr::Nix
    } else if has_bin("port") {
        PkgMgr::Port
    } else {
        PkgMgr::Apt
    }
}

pub fn build_pkg_for(mgr: PkgMgr, ans: &[String]) -> String {
    let act = ans.first().map(|s| clean_answer(s)).unwrap_or_default();
    if act == "upgrade" {
        return match mgr {
            PkgMgr::Apt => "sudo apt update && sudo apt upgrade".to_string(),
            PkgMgr::Pacman => "sudo pacman -Syu".to_string(),
            PkgMgr::Dnf => "sudo dnf upgrade".to_string(),
            PkgMgr::Brew => "brew update && brew upgrade".to_string(),
            PkgMgr::Zypper => "sudo zypper update".to_string(),
            PkgMgr::Apk => "sudo apk update && sudo apk upgrade".to_string(),
            PkgMgr::FreeBsdPkg => "sudo pkg upgrade".to_string(),
            PkgMgr::Xbps => "sudo xbps-install -Su".to_string(),
            PkgMgr::Emerge => "sudo emerge -uDN @world".to_string(),
            PkgMgr::Nix => "nix profile upgrade --all".to_string(),
            PkgMgr::Port => "sudo port selfupdate && sudo port upgrade outdated".to_string(),
        };
    }
    let pkg = ans
        .get(1)
        .map(|s| strip_leading_dashes(s, "htop"))
        .unwrap_or_else(|| "htop".into());
    let qp = shell_quote_arg(&pkg);
    match (mgr, act.as_str()) {
        (PkgMgr::Apt, "search") => format!("apt-cache search {qp}"),
        (PkgMgr::Apt, "remove") => format!("sudo apt remove {qp}"),
        (PkgMgr::Apt, _) => format!("sudo apt install {qp}"),
        (PkgMgr::Pacman, "search") => format!("pacman -Ss {qp}"),
        (PkgMgr::Pacman, "remove") => format!("sudo pacman -R {qp}"),
        (PkgMgr::Pacman, _) => format!("sudo pacman -S {qp}"),
        (PkgMgr::Dnf, "search") => format!("dnf search {qp}"),
        (PkgMgr::Dnf, "remove") => format!("sudo dnf remove {qp}"),
        (PkgMgr::Dnf, _) => format!("sudo dnf install {qp}"),
        (PkgMgr::Brew, "search") => format!("brew search {qp}"),
        (PkgMgr::Brew, "remove") => format!("brew uninstall {qp}"),
        (PkgMgr::Brew, _) => format!("brew install {qp}"),
        (PkgMgr::Zypper, "search") => format!("zypper search {qp}"),
        (PkgMgr::Zypper, "remove") => format!("sudo zypper remove {qp}"),
        (PkgMgr::Zypper, _) => format!("sudo zypper install {qp}"),
        (PkgMgr::Apk, "search") => format!("apk search {qp}"),
        (PkgMgr::Apk, "remove") => format!("sudo apk del {qp}"),
        (PkgMgr::Apk, _) => format!("sudo apk add {qp}"),
        (PkgMgr::FreeBsdPkg, "search") => format!("pkg search {qp}"),
        (PkgMgr::FreeBsdPkg, "remove") => format!("sudo pkg delete {qp}"),
        (PkgMgr::FreeBsdPkg, _) => format!("sudo pkg install {qp}"),
        (PkgMgr::Xbps, "search") => format!("xbps-query -Rs {qp}"),
        (PkgMgr::Xbps, "remove") => format!("sudo xbps-remove -R {qp}"),
        (PkgMgr::Xbps, _) => format!("sudo xbps-install {qp}"),
        (PkgMgr::Emerge, "search") => format!("emerge --search {qp}"),
        (PkgMgr::Emerge, "remove") => format!("sudo emerge --unmerge {qp}"),
        (PkgMgr::Emerge, _) => format!("sudo emerge {qp}"),
        (PkgMgr::Nix, "search") => format!("nix search nixpkgs {qp}"),
        (PkgMgr::Nix, "remove") => format!("nix profile remove {qp}"),
        (PkgMgr::Nix, _) => format!("nix profile install nixpkgs#{qp}"),
        (PkgMgr::Port, "search") => format!("port search {qp}"),
        (PkgMgr::Port, "remove") => format!("sudo port uninstall {qp}"),
        (PkgMgr::Port, _) => format!("sudo port install {qp}"),
    }
}

fn build_pkg(ans: &[String]) -> String {
    apply_priv_prefix(build_pkg_for(detect_pkg_mgr(), ans), detect_priv_prefix())
}

fn build_disk(ans: &[String]) -> String {
    match ans.first().map(|s| clean_answer(s)).as_deref().unwrap_or("folders") {
        "drives" => "df -h".to_string(),
        "top" => "du -sk -- ./* 2>/dev/null | sort -nr | head -n 15".to_string(),
        _ => "du -sh -- ./* 2>/dev/null || du -sh .".to_string(),
    }
}

fn skip_git_msg(ans: &[String]) -> bool {
    matches!(
        ans.first().map(|s| clean_answer(s)).as_deref(),
        Some("status" | "log")
    )
}

fn build_git(ans: &[String]) -> String {
    let act = ans.first().map(|s| clean_answer(s)).unwrap_or_default();
    let msg = ans
        .get(1)
        .map(|s| non_empty_or(s, "update"))
        .unwrap_or_else(|| "update".into());
    match act.as_str() {
        "commit" => format!("git add -A && git commit -m {}", shell_quote_arg(&msg)),
        "push" => format!("git add -A && git commit -m {} && git push", shell_quote_arg(&msg)),
        "log" => "git log --oneline -n 15".to_string(),
        _ => "git status".to_string(),
    }
}

fn build_watch_log(ans: &[String]) -> String {
    let file = ans
        .first()
        .map(|s| safe_path_arg(s, "app.log"))
        .unwrap_or_else(|| "app.log".into());
    format!("tail -f -- {}", shell_quote_arg(&file))
}

pub static WALKTHROUGHS: &[Walkthrough] = &[
    Walkthrough {
        id: "find-name",
        title: "Find files by name",
        preview_cmd: "find",
        keywords: "find search locate filename file folder extension pdf",
        steps: &[
            WalkthroughStep {
                question: "Which folder to search?",
                kind: StepKind::Choices(&[
                    (".", "Current folder"),
                    ("~", "Home folder"),
                    ("~/Downloads", "Downloads folder"),
                ]),
                skip_if: None,
            },
            WalkthroughStep {
                question: "Filename or pattern (e.g. *.pdf or report):",
                kind: StepKind::FreeText {
                    placeholder: "Type filename part or pattern...",
                    default: "*.txt",
                },
                skip_if: None,
            },
        ],
        build: build_find_name,
    },
    Walkthrough {
        id: "find-large",
        title: "Find big / large files",
        preview_cmd: "find",
        keywords: "find big large huge heavy file size mb gb storage cleanup",
        steps: &[
            WalkthroughStep {
                question: "Which folder to scan?",
                kind: StepKind::Choices(&[
                    (".", "Current folder"),
                    ("~/Downloads", "Downloads folder"),
                    ("~", "Home folder"),
                ]),
                skip_if: None,
            },
            WalkthroughStep {
                question: "Minimum file size?",
                kind: StepKind::Choices(&[
                    ("+10M", "Bigger than 10 MB"),
                    ("+100M", "Bigger than 100 MB"),
                    ("+500M", "Bigger than 500 MB"),
                    ("+1G", "Bigger than 1 GB"),
                ]),
                skip_if: None,
            },
        ],
        build: build_find_large,
    },
    Walkthrough {
        id: "search-text",
        title: "Search words inside files",
        preview_cmd: "rg",
        keywords: "grep rg search text word string inside file code content match",
        steps: &[
            WalkthroughStep {
                question: "What word or phrase to look for?",
                kind: StepKind::FreeText {
                    placeholder: "Type text to find inside files...",
                    default: "TODO",
                },
                skip_if: None,
            },
            WalkthroughStep {
                question: "Where to search?",
                kind: StepKind::Choices(&[(".", "Current folder"), ("~", "Home folder")]),
                skip_if: None,
            },
            WalkthroughStep {
                question: "How should it match?",
                kind: StepKind::Choices(&[
                    ("-i", "Ignore upper/lowercase"),
                    ("-l", "Only show matching filenames"),
                    ("-n", "Exact case with line numbers"),
                ]),
                skip_if: None,
            },
        ],
        build: build_search_text,
    },
    Walkthrough {
        id: "extract-archive",
        title: "Unzip or extract an archive",
        preview_cmd: "unzip / tar",
        keywords: "unzip unpack extract archive tar gz tgz zip 7z xz decompress open",
        steps: &[WalkthroughStep {
            question: "Pick or type the archive file to extract:",
            kind: StepKind::LocalFiles {
                exts: &[".zip", ".tar.gz", ".tgz", ".tar.xz", ".tar.zst", ".tar", ".7z", ".gz"],
            },
            skip_if: None,
        }],
        build: build_extract,
    },
    Walkthrough {
        id: "compress-archive",
        title: "Zip or compress a folder",
        preview_cmd: "tar / zip",
        keywords: "zip compress pack archive bundle tar gz tgz backup",
        steps: &[
            WalkthroughStep {
                question: "Pick or type the file/folder to compress:",
                kind: StepKind::LocalFiles { exts: &[] },
                skip_if: None,
            },
            WalkthroughStep {
                question: "Which archive format?",
                kind: StepKind::Choices(&[
                    ("tar.gz", ".tar.gz archive (Linux standard)"),
                    ("zip", ".zip file (works everywhere)"),
                ]),
                skip_if: None,
            },
        ],
        build: build_compress,
    },
    Walkthrough {
        id: "copy-files",
        title: "Copy a file or folder",
        preview_cmd: "cp",
        keywords: "copy duplicate backup cp clone file folder",
        steps: &[
            WalkthroughStep {
                question: "Which file or folder to copy?",
                kind: StepKind::LocalFiles { exts: &[] },
                skip_if: None,
            },
            WalkthroughStep {
                question: "New name or destination folder:",
                kind: StepKind::FreeText {
                    placeholder: "Destination path...",
                    default: "./copy",
                },
                skip_if: None,
            },
        ],
        build: build_copy,
    },
    Walkthrough {
        id: "move-rename",
        title: "Move or rename a file/folder",
        preview_cmd: "mv",
        keywords: "move rename mv relocate file folder",
        steps: &[
            WalkthroughStep {
                question: "Which file or folder to move or rename?",
                kind: StepKind::LocalFiles { exts: &[] },
                skip_if: None,
            },
            WalkthroughStep {
                question: "New name or destination path:",
                kind: StepKind::FreeText {
                    placeholder: "New name or folder...",
                    default: "./renamed",
                },
                skip_if: None,
            },
        ],
        build: build_move,
    },
    Walkthrough {
        id: "delete-file",
        title: "Delete a file or folder",
        preview_cmd: "rm",
        keywords: "delete remove erase trash rm folder directory clean",
        steps: &[
            WalkthroughStep {
                question: "Which file or folder to delete?",
                kind: StepKind::LocalFiles { exts: &[] },
                skip_if: None,
            },
            WalkthroughStep {
                question: "How carefully?",
                kind: StepKind::Choices(&[
                    ("-iv", "Ask confirmation first (safer)"),
                    ("-rvi", "Delete folder (asks confirmation)"),
                    ("-rf", "Force delete folder without asking"),
                ]),
                skip_if: None,
            },
        ],
        build: build_delete,
    },
    Walkthrough {
        id: "download-url",
        title: "Download a file from URL",
        preview_cmd: "curl",
        keywords: "download fetch url http https curl wget save file link",
        steps: &[WalkthroughStep {
            question: "Paste or type the URL to download:",
            kind: StepKind::FreeText {
                placeholder: "https://...",
                default: "https://example.com/file",
            },
            skip_if: None,
        }],
        build: build_download,
    },
    Walkthrough {
        id: "http-api",
        title: "Test an HTTP / REST API",
        preview_cmd: "curl | jq",
        keywords: "api http rest get post put delete curl endpoint json test request",
        steps: &[
            WalkthroughStep {
                question: "Which HTTP method?",
                kind: StepKind::Choices(&[
                    ("GET", "GET (fetch data)"),
                    ("POST", "POST (send data)"),
                    ("PUT", "PUT (update data)"),
                    ("DELETE", "DELETE (remove data)"),
                ]),
                skip_if: None,
            },
            WalkthroughStep {
                question: "Endpoint URL:",
                kind: StepKind::FreeText {
                    placeholder: "http://localhost:3000/...",
                    default: "http://localhost:3000",
                },
                skip_if: None,
            },
            WalkthroughStep {
                question: "Pretty-print JSON output?",
                kind: StepKind::Choices(&[
                    ("jq", "Yes, format with jq"),
                    ("raw", "No, show headers & raw text"),
                ]),
                skip_if: None,
            },
        ],
        build: build_http_api,
    },
    Walkthrough {
        id: "ports-check-kill",
        title: "Check open ports or stop app on port",
        preview_cmd: "ss / lsof",
        keywords: "port open listening network socket kill stop 3000 8080 5173 busy",
        steps: &[
            WalkthroughStep {
                question: "Which port?",
                kind: StepKind::Choices(&[
                    ("all", "Show ALL open listening ports"),
                    ("3000", "Port 3000"),
                    ("8080", "Port 8080"),
                    ("5173", "Port 5173"),
                ]),
                skip_if: None,
            },
            WalkthroughStep {
                question: "What to do with that port?",
                kind: StepKind::Choices(&[
                    ("show", "Show which app is using it"),
                    ("kill", "Kill the app using it"),
                ]),
                skip_if: Some(skip_port_action),
            },
        ],
        build: build_port_tool,
    },
    Walkthrough {
        id: "kill-app",
        title: "Stop / kill a frozen app",
        preview_cmd: "pkill",
        keywords: "kill stop quit close force freeze hang process app pkill",
        steps: &[
            WalkthroughStep {
                question: "App or process name to stop:",
                kind: StepKind::FreeText {
                    placeholder: "e.g. firefox, node, python...",
                    default: "firefox",
                },
                skip_if: None,
            },
            WalkthroughStep {
                question: "Normal stop or force kill?",
                kind: StepKind::Choices(&[
                    ("-TERM", "Normal stop (cleaner)"),
                    ("-9", "Force kill right now (-9)"),
                ]),
                skip_if: None,
            },
        ],
        build: build_kill_app,
    },
    Walkthrough {
        id: "manage-service",
        title: "Start, stop, or restart a service",
        preview_cmd: "systemctl",
        keywords: "service daemon systemd start stop restart status check reload enable",
        steps: &[
            WalkthroughStep {
                question: "What do you want the service to do?",
                kind: StepKind::Choices(&[
                    ("status", "Check if running (status)"),
                    ("restart", "Restart service"),
                    ("start", "Start service"),
                    ("stop", "Stop service"),
                    ("logs", "View recent error logs"),
                ]),
                skip_if: None,
            },
            WalkthroughStep {
                question: "Pick or type the service name:",
                kind: StepKind::DaemonTargets {
                    cmd: "__service_auto__",
                    subcmd: "",
                },
                skip_if: None,
            },
        ],
        build: build_service,
    },
    Walkthrough {
        id: "view-logs",
        title: "Check system or service logs",
        preview_cmd: "journalctl",
        keywords: "logs error debug crash journal journalctl service output",
        steps: &[
            WalkthroughStep {
                question: "Pick a service to inspect:",
                kind: StepKind::DaemonTargets {
                    cmd: "__service_auto__",
                    subcmd: "",
                },
                skip_if: None,
            },
            WalkthroughStep {
                question: "How should logs be shown?",
                kind: StepKind::Choices(&[
                    ("-n 50", "Last 50 lines"),
                    ("-f", "Follow live updates"),
                    ("-xe", "Jump to recent errors"),
                ]),
                skip_if: None,
            },
        ],
        build: build_logs,
    },
    Walkthrough {
        id: "ssh-connect",
        title: "Connect to a remote server (SSH)",
        preview_cmd: "ssh",
        keywords: "ssh remote server connect login host pi terminal",
        steps: &[WalkthroughStep {
            question: "Pick a saved server or type user@host:",
            kind: StepKind::DaemonTargets {
                cmd: "ssh",
                subcmd: "",
            },
            skip_if: None,
        }],
        build: build_ssh,
    },
    Walkthrough {
        id: "scp-upload",
        title: "Send a file to a remote server",
        preview_cmd: "scp",
        keywords: "scp upload send copy remote server ssh transfer file",
        steps: &[
            WalkthroughStep {
                question: "Which local file to send?",
                kind: StepKind::LocalFiles { exts: &[] },
                skip_if: None,
            },
            WalkthroughStep {
                question: "Pick destination server:",
                kind: StepKind::DaemonTargets {
                    cmd: "ssh",
                    subcmd: "",
                },
                skip_if: None,
            },
            WalkthroughStep {
                question: "Folder path on remote server:",
                kind: StepKind::FreeText {
                    placeholder: "Remote path (e.g. ~/Downloads)...",
                    default: "~/",
                },
                skip_if: None,
            },
        ],
        build: build_scp,
    },
    Walkthrough {
        id: "install-packages",
        title: "Install or update system packages",
        preview_cmd: "pkg manager",
        keywords: "install update upgrade uninstall remove package apt pacman dnf brew zypper software",
        steps: &[
            WalkthroughStep {
                question: "What package task?",
                kind: StepKind::Choices(&[
                    ("upgrade", "Update & upgrade system packages"),
                    ("install", "Install a new package"),
                    ("search", "Search available packages"),
                    ("remove", "Remove an installed package"),
                ]),
                skip_if: None,
            },
            WalkthroughStep {
                question: "Package name:",
                kind: StepKind::FreeText {
                    placeholder: "e.g. htop, ripgrep, ffmpeg...",
                    default: "htop",
                },
                skip_if: Some(skip_pkg_name),
            },
        ],
        build: build_pkg,
    },
    Walkthrough {
        id: "disk-usage",
        title: "Check disk space & folder sizes",
        preview_cmd: "du / df",
        keywords: "disk space free full storage size folder gb mb cleanup du df",
        steps: &[WalkthroughStep {
            question: "What do you want to check?",
            kind: StepKind::Choices(&[
                ("folders", "Size of each item in current folder"),
                ("top", "Top 15 largest items here (sorted)"),
                ("drives", "Free & used space on all drives"),
            ]),
            skip_if: None,
        }],
        build: build_disk,
    },
    Walkthrough {
        id: "git-flow",
        title: "Save, check, or push Git changes",
        preview_cmd: "git",
        keywords: "git commit push status history log save repo changes branch",
        steps: &[
            WalkthroughStep {
                question: "What Git step?",
                kind: StepKind::Choices(&[
                    ("status", "Check changed files (status)"),
                    ("commit", "Stage all & save commit"),
                    ("push", "Stage all, commit & push"),
                    ("log", "Show last 15 commits"),
                ]),
                skip_if: None,
            },
            WalkthroughStep {
                question: "Commit message:",
                kind: StepKind::FreeText {
                    placeholder: "Short note describing changes...",
                    default: "update",
                },
                skip_if: Some(skip_git_msg),
            },
        ],
        build: build_git,
    },
    Walkthrough {
        id: "watch-log",
        title: "Watch a log file update live",
        preview_cmd: "tail -f",
        keywords: "watch monitor tail follow live log file changes stream",
        steps: &[WalkthroughStep {
            question: "Pick or type file to watch:",
            kind: StepKind::LocalFiles {
                exts: &[".log", ".txt"],
            },
            skip_if: None,
        }],
        build: build_watch_log,
    },
];

pub fn build_preview(wt: &Walkthrough, answers: &[String]) -> String {
    if answers.is_empty() {
        return wt.preview_cmd.to_string();
    }
    let mut padded = answers.to_vec();
    while padded.len() < wt.steps.len() {
        let step = &wt.steps[padded.len()];
        let def = match step.kind {
            StepKind::Choices(opts) => opts.first().map(|o| o.0).unwrap_or("..."),
            StepKind::LocalFiles { .. } => "<file>",
            StepKind::DaemonTargets { .. } => "<target>",
            StepKind::FreeText { default, .. } => default,
        };
        padded.push(def.to_string());
    }
    (wt.build)(&padded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fuzzy_typo_and_goal_matching() {
        assert!(fuzzy_match_score("unzp", "unzip", "Unzip .zip archive", "").is_some());
        assert!(fuzzy_match_score("comprss", "zip", "Create archive", "compress").is_some());
        assert!(fuzzy_match_score(
            "fnd big fil",
            "Find big / large files",
            "",
            WALKTHROUGHS[1].keywords
        )
        .is_some());
        assert!(fuzzy_match_score(
            "how to restart a service",
            "Start, stop, or restart a service",
            "",
            WALKTHROUGHS[12].keywords
        )
        .is_some());
        assert!(fuzzy_match_score(
            "kil port 3000",
            "Check open ports or stop app on port",
            "",
            WALKTHROUGHS[10].keywords
        )
        .is_some());
    }

    #[test]
    fn test_walkthrough_builders_and_skip_if() {
        let wt_large = &WALKTHROUGHS[1];
        assert_eq!(
            (wt_large.build)(&["~/Downloads".into(), "+100M".into()]),
            "find ~/Downloads -type f -size +100M"
        );

        let wt_ext = &WALKTHROUGHS[3];
        assert_eq!((wt_ext.build)(&["my pack.zip".into()]), "unzip 'my pack.zip'");
        assert_eq!((wt_ext.build)(&["src.tar.gz".into()]), "tar -xzvf src.tar.gz");

        let wt_pkg = WALKTHROUGHS.iter().find(|w| w.id == "install-packages").unwrap();
        let skip = wt_pkg.steps[1].skip_if.unwrap();
        assert!(skip(&["upgrade".into()]));
        assert!(!skip(&["install".into()]));

        assert_eq!(
            build_pkg_for(PkgMgr::Pacman, &["upgrade".into()]),
            "sudo pacman -Syu"
        );
        assert_eq!(
            build_pkg_for(PkgMgr::Brew, &["install".into(), "ripgrep".into()]),
            "brew install ripgrep"
        );
        assert_eq!(
            build_pkg_for(PkgMgr::Dnf, &["search".into(), "htop".into()]),
            "dnf search htop"
        );
    }

    #[test]
    fn test_walkthrough_shell_safety_and_portability() {
        assert_eq!(
            build_port_tool_for(true, true, false, &["3000); id #".into(), "kill".into()]),
            "ss -tulpn"
        );
        assert_eq!(
            build_port_tool_for(true, false, false, &["+3000".into(), "show".into()]),
            "lsof -iTCP -sTCP:LISTEN -P -n"
        );
        assert_eq!(
            build_port_tool_for(true, false, false, &["0".into(), "show".into()]),
            "lsof -iTCP -sTCP:LISTEN -P -n"
        );
        assert_eq!(
            build_port_tool_for(true, false, false, &["8080".into(), "kill".into()]),
            "lsof -t -iTCP:8080 -sTCP:LISTEN | while read -r pid; do kill \"$pid\"; done"
        );
        assert_eq!(
            build_port_tool_for(false, true, true, &["8080".into(), "show".into()]),
            "ss -tulpn 'sport = :8080'"
        );

        assert_eq!(
            build_scp(&["a:b.txt".into(), "myhost".into(), "~/my dir; id".into()]),
            "scp -- ./a:b.txt 'myhost:~/my dir; id'"
        );
        assert_eq!(
            build_scp(&["-flag.txt".into(), "server".into(), "~/".into()]),
            "scp -- ./-flag.txt server:~/"
        );

        assert_eq!(
            build_search_text_for(true, &["--pre=evil".into(), ".".into(), "-i; id".into()]),
            "rg -i -- --pre=evil ."
        );
        assert_eq!(
            build_search_text_for(false, &["TODO".into(), "-src".into(), "-n".into()]),
            "grep -rn -- TODO ./-src"
        );
        assert_eq!(
            build_delete(&["-rf".into(), "-rf; id".into()]),
            "rm -iv -- ./-rf"
        );
        assert_eq!(
            build_http_api_for(false, false, &[
                "GET; id".into(),
                "https://example.com".into(),
                "jq".into(),
            ]),
            "curl -iX GET -- https://example.com"
        );
        assert_eq!(
            build_service_for(true, false, false, false, &["restart; id".into(), "-nginx".into()]),
            "systemctl status -- nginx"
        );
        assert_eq!(
            build_logs_for(false, true, &["ssh".into(), "-f; id".into()]),
            "log show --last 30m --process ssh --style compact"
        );
        assert_eq!(
            build_logs_for(false, true, &["Finder".into(), "-f".into()]),
            "log stream --process Finder --style compact"
        );
        assert_eq!(
            build_extract_for(true, true, &["-evil.tar.zst".into()]),
            "zstd -dc ./-evil.tar.zst | tar -xvf -"
        );
        assert_eq!(
            build_compress(&["/".into(), "tar.gz".into()]),
            "tar -czvf archive.tar.gz /"
        );
        assert_eq!(
            build_compress(&["..".into(), "zip".into()]),
            "zip -r archive.zip .."
        );
        assert_eq!(
            build_find_name(&["-delete".into(), "foo".into()]),
            "find ./-delete -iname '*foo*'"
        );
        assert_eq!(
            build_find_large(&["!".into(), "-exec".into()]),
            "find './!' -type f -size +10M"
        );
        assert_eq!(
            build_pkg_for(PkgMgr::Apt, &["install".into(), "-oAPT::evil".into()]),
            "sudo apt install oAPT::evil"
        );
        assert_eq!(build_pkg_for(PkgMgr::FreeBsdPkg, &["upgrade".into()]), "sudo pkg upgrade");
        assert_eq!(build_pkg_for(PkgMgr::Xbps, &["install".into(), "neovim".into()]), "sudo xbps-install neovim");
        assert_eq!(build_pkg_for(PkgMgr::Emerge, &["search".into(), "ripgrep".into()]), "emerge --search ripgrep");
        assert_eq!(build_pkg_for(PkgMgr::Nix, &["install".into(), "fd".into()]), "nix profile install nixpkgs#fd");
        assert_eq!(build_pkg_for(PkgMgr::Port, &["install".into(), "jq".into()]), "sudo port install jq");
        assert_eq!(build_port_tool_ext(false, false, false, true, false, &["8080".into()]), "sockstat -l46 -P tcp -p 8080");
        assert_eq!(build_port_tool_ext(false, false, false, false, true, &["all".into()]), "netstat -an");
        assert_eq!(build_service_ext(false, false, false, true, false, false, &["restart".into(), "nginx".into()]), "sudo service nginx restart");
        assert_eq!(build_service_ext(false, false, false, false, true, false, &["status".into(), "sshd".into()]), "sudo sv status sshd");
        assert!(build_disk(&[]).contains("|| du -sh ."));
    }
}
