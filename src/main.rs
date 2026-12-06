mod categories;
mod curated_specs;
mod engine;
mod index;
mod lexer;
mod model;
mod parsers;
mod providers;
mod server;
mod tui;

use std::env;
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::process;

use categories::{category_by_index, ALL_TAB_IDX, CATEGORIES};
use engine::SuggestEngine;
use model::{sanitize_command_line, sanitize_field};

fn write_out(s: &str) {
    let mut out = io::stdout().lock();
    if let Err(e) = out.write_all(s.as_bytes()).and_then(|_| out.flush()) {
        if e.kind() == ErrorKind::BrokenPipe {
            process::exit(0);
        }
    }
}

fn writeln_out(s: &str) {
    let mut out = io::stdout().lock();
    if let Err(e) = writeln!(out, "{s}").and_then(|_| out.flush()) {
        if e.kind() == ErrorKind::BrokenPipe {
            process::exit(0);
        }
    }
}

const ZSH_PLUGIN_SRC: &str = include_str!("../contrib/zsh-suggestd.zsh");
const BASH_PLUGIN_SRC: &str = include_str!("../contrib/zsh-suggestd.bash");
const FISH_PLUGIN_SRC: &str = include_str!("../contrib/zsh-suggestd.fish");
const SYSTEMD_UNIT_SRC: &str = include_str!("../contrib/zsh-suggestd.service");
const LAUNCHD_PLIST_SRC: &str = include_str!("../contrib/com.zsh-suggestd.daemon.plist");

fn render_systemd_unit(exe: Option<&std::path::Path>) -> String {
    if let Some(p) = exe {
        if p.is_absolute() {
            if let Some(s) = p.to_str() {
                if !s.is_empty() && !s.chars().any(|c| c.is_control() || c == '"') {
                    let exec_start = if s.chars().any(char::is_whitespace) {
                        format!("\"{s}\"")
                    } else {
                        s.to_string()
                    };
                    return SYSTEMD_UNIT_SRC.replace(
                        "ExecStart=%h/.local/bin/zsh-suggestd daemon",
                        &format!("ExecStart={exec_start} daemon"),
                    );
                }
            }
        }
    }
    SYSTEMD_UNIT_SRC.to_string()
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

fn render_launchd_plist(exe: Option<&std::path::Path>) -> String {
    let bin_path = exe
        .filter(|p| p.is_absolute())
        .and_then(|p| p.to_str())
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        .unwrap_or("/usr/local/bin/zsh-suggestd");
    LAUNCHD_PLIST_SRC.replace("__ZSH_SUGGESTD_BIN__", &xml_escape(bin_path))
}

fn usage_text() -> &'static str {
    "Usage:\n  \
     zsh-suggestd daemon\n  \
     zsh-suggestd status\n  \
     zsh-suggestd reload\n  \
     zsh-suggestd init <zsh|bash|fish|systemd|launchd>\n  \
     zsh-suggestd tui [--shell <zsh|bash|fish>] [--ascii] [--no-color] [--cwd <dir>] [--initial <buf>]\n  \
     zsh-suggestd suggest [--cwd <dir>] <buffer>\n  \
     zsh-suggestd list [--cwd <dir>] <buffer>\n  \
     zsh-suggestd picker-list [--cwd <dir>] --kind <flag|subcmd|value|target> <buffer>\n  \
     zsh-suggestd actions [--cwd <dir>] [--prev <cmd>] <buffer>\n  \
     zsh-suggestd explain <buffer>\n  \
     zsh-suggestd safety <buffer>\n  \
     zsh-suggestd menu [--mode all|pipe] [--category <cat>]\n  \
     zsh-suggestd preview [--cwd <dir>] <cmd> [subcmd]\n  \
     zsh-suggestd tab [--mode all|pipe] <init|next|prev|auto-expand|0..9> <tab_file>\n  \
     zsh-suggestd --version | --help"
}

fn print_usage() {
    eprintln!("{}", usage_text());
}

fn absolutize_cwd(raw: String) -> String {
    let p = std::path::Path::new(&raw);
    if p.is_absolute() {
        return raw;
    }
    env::current_dir()
        .map(|cur| {
            let joined = if raw == "." { cur } else { cur.join(p) };
            joined.to_string_lossy().to_string()
        })
        .unwrap_or(raw)
}

fn parse_query_args(args: &[String]) -> (String, String) {
    let mut cwd = env::current_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| ".".to_string());
    let mut parts = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        if args[i] == "--cwd" && i + 1 < args.len() {
            cwd = absolutize_cwd(args[i + 1].clone());
            i += 2;
            continue;
        }
        parts.push(args[i].as_str());
        i += 1;
    }
    (cwd, parts.join(" "))
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        print_usage();
        process::exit(2);
    }

    match args[1].as_str() {
        "--version" | "-V" | "version" => {
            writeln_out(&format!("zsh-suggestd {}", env!("CARGO_PKG_VERSION")));
        }
        "--help" | "-h" | "help" => {
            writeln_out(usage_text());
        }
        "init" => match args.get(2).map(|s| s.as_str()) {
            Some("zsh") => write_out(ZSH_PLUGIN_SRC),
            Some("bash") => write_out(BASH_PLUGIN_SRC),
            Some("fish") => write_out(FISH_PLUGIN_SRC),
            Some("systemd") => write_out(&render_systemd_unit(env::current_exe().ok().as_deref())),
            Some("launchd") => write_out(&render_launchd_plist(env::current_exe().ok().as_deref())),
            _ => {
                eprintln!("Usage: zsh-suggestd init <zsh|bash|fish|systemd|launchd>");
                process::exit(2);
            }
        },
        "daemon" => {
            if let Err(e) = server::run_daemon() {
                eprintln!("zsh-suggestd daemon error: {e}");
                process::exit(1);
            }
        }
        "status" => {
            if let Some(resp) = server::query_socket("STATUS\n") {
                write_out(&resp);
            } else {
                eprintln!("zsh-suggestd daemon is not running");
                process::exit(1);
            }
        }
        "reload" => {
            if let Some(resp) = server::query_socket("RELOAD\n") {
                write_out(&resp);
            } else {
                eprintln!("zsh-suggestd daemon is not running");
                process::exit(1);
            }
        }
        "suggest" => {
            let (cwd, buf) = parse_query_args(&args[2..]);
            let req = format!(
                "SUGGEST\t{}\t{}\n",
                cwd.replace(['\t', '\n', '\r'], " "),
                buf.replace(['\t', '\n', '\r'], " ")
            );
            if let Some(resp) = server::query_socket(&req) {
                write_out(&resp);
            } else {
                let engine = SuggestEngine::new();
                if let Some((full_buf, item, count)) = engine.query_suggest(&cwd, &buf) {
                    writeln_out(&format!(
                        "{}\t{}\t{}\t{}",
                        sanitize_command_line(&full_buf),
                        sanitize_field(&item.desc),
                        item.kind.as_str(),
                        count
                    ));
                }
            }
        }
        "list" => {
            let (cwd, buf) = parse_query_args(&args[2..]);
            let req = format!(
                "LIST\t{}\t{}\n",
                cwd.replace(['\t', '\n', '\r'], " "),
                buf.replace(['\t', '\n', '\r'], " ")
            );
            if let Some(resp) = server::query_socket(&req) {
                write_out(&resp);
            } else {
                let engine = SuggestEngine::new();
                for it in engine.query_list(&cwd, &buf).into_iter().take(250) {
                    writeln_out(&format!(
                        "{}\t{}\t{}\t{}",
                        sanitize_field(&it.insert),
                        sanitize_field(&it.label),
                        it.kind.as_str(),
                        sanitize_field(&it.desc)
                    ));
                }
            }
        }
        "picker-list" => {
            let mut cwd = env::current_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|_| ".".to_string());
            let mut kind = "flag".to_string();
            let mut parts = Vec::new();
            let mut i = 2usize;
            while i < args.len() {
                if args[i] == "--cwd" && i + 1 < args.len() {
                    cwd = absolutize_cwd(args[i + 1].clone());
                    i += 2;
                } else if args[i] == "--kind" && i + 1 < args.len() {
                    kind = args[i + 1].clone();
                    i += 2;
                } else {
                    parts.push(args[i].as_str());
                    i += 1;
                }
            }
            let buf = parts.join(" ");
            let req = format!(
                "STYLED_LIST\t{}\t{}\t{}\n",
                cwd.replace(['\t', '\n', '\r'], " "),
                kind.replace(['\t', '\n', '\r'], " "),
                buf.replace(['\t', '\n', '\r'], " ")
            );
            if let Some(resp) = server::query_socket(&req) {
                write_out(&resp);
            } else {
                let engine = SuggestEngine::new();
                write_out(&engine.format_styled_list(&cwd, &buf, &kind));
            }
        }
        "explain" => {
            let buf = args[2..].join(" ");
            let req = format!("EXPLAIN\t{}\n", buf.replace(['\t', '\n', '\r'], " "));
            if let Some(resp) = server::query_socket(&req) {
                write_out(&resp);
            } else {
                let engine = SuggestEngine::new();
                let exp = engine.explain_command(&buf);
                if !exp.is_empty() {
                    writeln_out(&exp);
                }
            }
        }
        "safety" => {
            let buf = args[2..].join(" ");
            let req = format!("SAFETY\t{}\n", buf.replace(['\t', '\n', '\r'], " "));
            if let Some(resp) = server::query_socket(&req) {
                write_out(&resp);
            } else {
                let engine = SuggestEngine::new();
                let warn = engine.safety_check(&buf);
                if !warn.is_empty() {
                    writeln_out(&warn);
                }
            }
        }
        "actions" => {
            let mut cwd = env::current_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|_| ".".to_string());
            let mut prev_cmd = String::new();
            let mut parts = Vec::new();
            let mut i = 2usize;
            while i < args.len() {
                if args[i] == "--cwd" && i + 1 < args.len() {
                    cwd = absolutize_cwd(args[i + 1].clone());
                    i += 2;
                } else if args[i] == "--prev" && i + 1 < args.len() {
                    prev_cmd = args[i + 1].clone();
                    i += 2;
                } else {
                    parts.push(args[i].as_str());
                    i += 1;
                }
            }
            let buf = parts.join(" ");
            let req = format!(
                "ACTIONS\t{}\t{}\t{}\n",
                cwd.replace(['\t', '\n', '\r'], " "),
                prev_cmd.replace(['\t', '\n', '\r'], " "),
                buf.replace(['\t', '\n', '\r'], " ")
            );
            if let Some(resp) = server::query_socket(&req) {
                write_out(&resp);
            } else {
                let engine = SuggestEngine::new();
                let prev_opt = if prev_cmd.is_empty() {
                    None
                } else {
                    Some(prev_cmd.as_str())
                };
                write_out(&engine.format_builder_actions(&cwd, &buf, prev_opt));
            }
        }
        "menu" => {
            let mut cat = "★ Essentials".to_string();
            let mut mode = "all".to_string();
            let mut i = 2usize;
            while i < args.len() {
                if args[i] == "--category" && i + 1 < args.len() {
                    cat = args[i + 1].clone();
                    i += 2;
                } else if args[i] == "--mode" && i + 1 < args.len() {
                    mode = args[i + 1].clone();
                    i += 2;
                } else {
                    cat = args[i].clone();
                    i += 1;
                }
            }
            let pipe_only = mode.eq_ignore_ascii_case("pipe");
            let req = format!(
                "MENU\t{}\t{}\n",
                cat.replace(['\t', '\n', '\r'], " "),
                mode.replace(['\t', '\n', '\r'], " ")
            );
            if let Some(resp) = server::query_socket(&req) {
                write_out(&resp);
            } else {
                let engine = SuggestEngine::new();
                write_out(&engine.format_menu_rows(&cat, pipe_only));
            }
        }
        "preview" => {
            let (cwd, rest) = parse_query_args(&args[2..]);
            let mut toks = rest.split_whitespace();
            let cmd = toks.next().unwrap_or("");
            let sub = toks.next().unwrap_or("");
            let req = format!(
                "PREVIEW\t{}\t{}\t{}\n",
                cwd.replace(['\t', '\n', '\r'], " "),
                cmd.replace(['\t', '\n', '\r'], " "),
                sub.replace(['\t', '\n', '\r'], " ")
            );
            if let Some(resp) = server::query_socket(&req) {
                write_out(&resp);
            } else {
                let engine = SuggestEngine::new();
                let sub_opt = if sub.is_empty() { None } else { Some(sub) };
                write_out(&engine.format_preview(&cwd, cmd, sub_opt));
            }
        }
        "tab" => {
            let mut mode = "all".to_string();
            let mut pos = Vec::new();
            let mut i = 2usize;
            while i < args.len() {
                if args[i] == "--mode" && i + 1 < args.len() {
                    mode = args[i + 1].clone();
                    i += 2;
                } else {
                    pos.push(args[i].as_str());
                    i += 1;
                }
            }
            if pos.len() < 2 {
                print_usage();
                process::exit(2);
            }
            let op = pos[0];
            let tab_file = pos[1];
            let pipe_only = mode.eq_ignore_ascii_case("pipe");
            let total = CATEGORIES.len();
            let cur = fs::read_to_string(tab_file)
                .ok()
                .and_then(|s| s.trim().parse::<usize>().ok())
                .unwrap_or(0)
                % total;

            if op == "auto-expand" {
                let match_cnt = env::var("FZF_MATCH_COUNT").unwrap_or_default();
                let query = env::var("FZF_QUERY").unwrap_or_default();
                if cur == ALL_TAB_IDX || match_cnt != "0" || query.trim().is_empty() {
                    return;
                }
            }

            let next_idx = match op {
                "init" => 0,
                "next" => (cur + 1) % total,
                "prev" => (cur + total - 1) % total,
                "auto-expand" => ALL_TAB_IDX,
                other => other.parse::<usize>().unwrap_or(cur).min(total - 1),
            };
            let _ = fs::write(tab_file, format!("{next_idx}\n"));

            let payload = if let Some(resp) =
                server::query_socket(&format!("TAB\t{next_idx}\t{mode}\n"))
            {
                resp
            } else {
                let engine = SuggestEngine::new();
                format!(
                    "{}\n{}\n{}\n",
                    category_by_index(next_idx),
                    engine.category_label(next_idx, pipe_only),
                    engine.format_tab_header(next_idx, pipe_only)
                )
            };

            let mut lines = payload.lines();
            let cat = lines.next().unwrap_or("★ Essentials");
            let label = lines.next().unwrap_or(" ★ Essentials ");
            let header = lines.collect::<Vec<_>>().join("\n");

            if op == "init" {
                if header.is_empty() {
                    write_out("");
                } else {
                    writeln_out(&header);
                }
            } else {
                let safe_cat = cat.replace('\'', "");
                let safe_mode = if pipe_only { "pipe" } else { "all" };
                let safe_label = label.replace('~', "-");
                let safe_header = header.replace('~', "-");
                writeln_out(&format!(
                    "reload(zsh-suggestd menu --mode {safe_mode} --category '{safe_cat}')+change-header~{safe_header}~+change-list-label~{safe_label}~+first"
                ));
            }
        }
        "tui" => {
            let mut cwd = env::current_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|_| ".".to_string());
            let mut initial = String::new();
            let mut shell = "zsh".to_string();
            let mut render_opts = tui::render::RenderOptions::from_env();
            let mut i = 2usize;
            while i < args.len() {
                if args[i] == "--cwd" && i + 1 < args.len() {
                    cwd = absolutize_cwd(args[i + 1].clone());
                    i += 2;
                } else if args[i] == "--initial" && i + 1 < args.len() {
                    initial = args[i + 1].clone();
                    i += 2;
                } else if args[i] == "--shell" && i + 1 < args.len() {
                    shell = args[i + 1].clone();
                    i += 2;
                } else if args[i] == "--ascii" {
                    render_opts.ascii = true;
                    i += 1;
                } else if args[i] == "--no-color" {
                    render_opts.no_color = true;
                    i += 1;
                } else {
                    i += 1;
                }
            }
            match tui::run_tui_with_opts(&cwd, &initial, &shell, render_opts) {
                tui::TuiOutcome::Run(cmd) => {
                    let clean = sanitize_command_line(&cmd);
                    if clean.is_empty() {
                        process::exit(1);
                    }
                    writeln_out(&format!("RUN\t{clean}"));
                }
                tui::TuiOutcome::Edit(cmd) => {
                    let clean = sanitize_command_line(&cmd);
                    if clean.is_empty() {
                        process::exit(1);
                    }
                    writeln_out(&format!("EDIT\t{clean}"));
                }
                tui::TuiOutcome::Cancelled => process::exit(1),
            }
        }
        _ => {
            print_usage();
            process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn test_embedded_zsh_plugin_and_systemd_unit() {
        assert!(!ZSH_PLUGIN_SRC.is_empty());
        assert!(ZSH_PLUGIN_SRC.contains("suggestd-fzf-pick"));
        assert!(SYSTEMD_UNIT_SRC.contains("ExecStart=%h/.local/bin/zsh-suggestd daemon"));

        let default_unit = render_systemd_unit(None);
        assert!(default_unit.contains("ExecStart=%h/.local/bin/zsh-suggestd daemon"));

        let cargo_unit = render_systemd_unit(Some(Path::new("/home/alice/.cargo/bin/zsh-suggestd")));
        assert!(cargo_unit.contains("ExecStart=/home/alice/.cargo/bin/zsh-suggestd daemon"));
        assert!(!cargo_unit.contains("%h/.local/bin/zsh-suggestd daemon"));

        let spaced_unit = render_systemd_unit(Some(Path::new("/opt/my tools/bin/zsh-suggestd")));
        assert!(spaced_unit.contains("ExecStart=\"/opt/my tools/bin/zsh-suggestd\" daemon"));

        let bad_unit = render_systemd_unit(Some(Path::new("/tmp/bad\nExecStart=/evil")));
        assert!(bad_unit.contains("ExecStart=%h/.local/bin/zsh-suggestd daemon"));

        assert!(BASH_PLUGIN_SRC.contains("_suggestd_bash_tui"));
        assert!(FISH_PLUGIN_SRC.contains("_suggestd_fish_tui"));

        let default_plist = render_launchd_plist(None);
        assert!(default_plist.contains("<string>/usr/local/bin/zsh-suggestd</string>"));
        let escaped_plist = render_launchd_plist(Some(Path::new("/opt/a&b<c>/bin/zsh-suggestd")));
        assert!(escaped_plist.contains("/opt/a&amp;b&lt;c&gt;/bin/zsh-suggestd"));
        let bad_plist = render_launchd_plist(Some(Path::new("/tmp/bad\n<key>Evil</key>")));
        assert!(bad_plist.contains("<string>/usr/local/bin/zsh-suggestd</string>"));
    }
}
