use std::collections::HashSet;

use crate::index::find_system_bin;
use crate::model::{sanitize_field, FlagSpec};
use crate::parsers::help_text::{parse_help_output, run_cmd_bounded};

pub fn parse_man_text(text: &str) -> Vec<FlagSpec> {
    let lines: Vec<&str> = text.lines().collect();
    let mut in_options = false;
    let mut section_lines = Vec::new();

    for line in &lines {
        let trimmed = line.trim();
        let indent = line.chars().take_while(|c| *c == ' ').count();
        if indent == 0 && !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_uppercase() || c == ' ' || c == '/') {
            if trimmed.contains("OPTIONS") {
                in_options = true;
                continue;
            } else if in_options {
                break;
            }
        }
        if in_options {
            section_lines.push(*line);
        }
    }

    if section_lines.is_empty() {
        // Fallback: run parse_help_output on full man text (catches SYNOPSIS/DESCRIPTION flags too)
        let (_, fl) = parse_help_output(text);
        return fl;
    }

    let section_str = section_lines.join("\n");
    let (_, mut flags) = parse_help_output(&section_str);
    for fl in &mut flags {
        fl.source = "man".to_string();
        if fl.desc.is_empty() {
            fl.desc = "documented option".to_string();
        }
    }
    flags
}

pub fn probe_man_page(
    cmd: &str,
    subcmd: Option<&str>,
    man_pages: &HashSet<String>,
) -> Vec<FlagSpec> {
    let target = match subcmd {
        Some(sub) => format!("{cmd}-{sub}"),
        None => cmd.to_string(),
    };
    if !man_pages.contains(&target) {
        return Vec::new();
    }
    let Some(man_bin) = find_system_bin(
        "man",
        &[
            "/usr/bin/man",
            "/usr/local/bin/man",
            "/opt/homebrew/bin/man",
            "/home/linuxbrew/.linuxbrew/bin/man",
            "/opt/local/bin/man",
            "/run/current-system/sw/bin/man",
        ],
    ) else {
        return Vec::new();
    };
    let Some(txt) = run_cmd_bounded(
        &man_bin,
        &[&target],
        &[("MANWIDTH", "100")],
        1500,
        262_144,
    ) else {
        return Vec::new();
    };
    let mut fls = parse_man_text(&txt);
    for f in &mut fls {
        f.desc = sanitize_field(&f.desc);
    }
    fls
}
