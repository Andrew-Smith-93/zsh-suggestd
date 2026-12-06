use std::collections::HashSet;
use std::fs;
use std::path::Path;

use crate::model::sanitize_command_line;
use crate::tui::walkthroughs::{fuzzy_match_score, WALKTHROUGHS};

pub const TOP_DISCLOSURE: usize = 6;

pub const NORMAL_TABS: &[&str] = &[
    "★ Popular",
    "✦ Guided",
    "✦ Ask AI",
    "Files",
    "System",
    "All",
];

pub const PIPE_TABS: &[&str] = &[
    "★ Popular",
    "✦ Recipes",
    "Text",
    "Files",
    "All",
];

pub const AI_EXAMPLES: &[&str] = &[
    "find all pdf files bigger than 10MB in Downloads",
    "show open listening ports and which app owns them",
    "zip the current folder cleanly into backup.tar.gz",
    "list hidden files here sorted by largest size",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuEntry {
    pub is_recipe: bool,
    pub insert: String,
    pub category: String,
    pub desc: String,
    pub essential: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionItem {
    pub insert: String,
    pub label: String,
    pub desc: String,
    pub takes_value: bool,
    pub values: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Default)]
pub struct DaemonState {
    pub is_wrapper: bool,
    pub has_args: bool,
    pub subcmd_count: usize,
    pub target_count: usize,
    pub target_label: String,
    pub flag_count: usize,
    pub can_pipe: bool,
    pub has_redir: bool,
    pub pending_kind: String, // "", "value", "arg_for_flag"
    pub pending_flag: String,
    pub pending_hint: String,
    pub pending_desc: String,
    pub explain: String,
    pub safety: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CmdMode {
    Root,
    SudoWrap,
    Pipe,
    And,
    Or,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubCardKind {
    Target,
    Flags,
    Arg,
    Pipe,
    ChainSave,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubCard {
    pub kind: HubCardKind,
    pub icon: &'static str,
    pub title: String,
    pub subtitle: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinishBtn {
    Run,
    Edit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum View {
    PickCmd { mode: CmdMode },
    PickSubcmd,
    Hub,
    PickFlags,
    PickValue,
    PickTarget,
    PickArg { redir_op: Option<String> },
    PickChain,
    Walkthrough {
        wt_idx: usize,
        step_idx: usize,
        answers: Vec<String>,
    },
    AskAi,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickRow {
    Walkthrough(usize),
    Command(usize),
    AskAi(String),
    AiExample(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HitAction {
    Undo,
    Clear,
    Tab(usize),
    ShowAll,
    Row(usize),
    ApplyFlags,
    Back,
    SkipToHub,
    UseTypedArg,
    OpenAskAi,
    AiSubmit,
    AiCustomize,
    RunNow,
    PutOnPrompt,
}

#[derive(Debug, Clone)]
pub struct HitBox {
    pub row: u16,
    pub col_start: u16,
    pub col_end: u16, // inclusive 1-based terminal column
    pub action: HitAction,
}

pub struct ListFilterResult {
    pub indices: Vec<usize>,
    pub total_matches: usize,
    pub has_show_more: bool,
}

pub struct PickFilterResult {
    pub rows: Vec<PickRow>,
    pub total_matches: usize,
    pub has_show_more: bool,
    pub cross_tab_search: bool,
}

pub fn simplify_desc(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let clean = trimmed.replace(['\t', '\n', '\r'], " ");
    let shortened = if clean.chars().count() > 28 {
        if let Some((before_paren, _)) = clean.split_once(" (") {
            if before_paren.trim().chars().count() >= 10 {
                before_paren.trim()
            } else {
                clean.as_str()
            }
        } else if let Some((before_semi, _)) = clean.split_once("; ") {
            if before_semi.trim().chars().count() >= 10 {
                before_semi.trim()
            } else {
                clean.as_str()
            }
        } else {
            clean.as_str()
        }
    } else {
        clean.as_str()
    };
    let no_dot = shortened.trim_end_matches('.');
    if no_dot.chars().count() <= max_chars {
        return no_dot.to_string();
    }
    if max_chars <= 1 {
        return "…".to_string();
    }
    let mut out: String = no_dot.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

pub fn tabs_for_mode(pipe_mode: bool) -> &'static [&'static str] {
    if pipe_mode {
        PIPE_TABS
    } else {
        NORMAL_TABS
    }
}

pub fn matches_tab(entry: &MenuEntry, tab: &str, pipe_mode: bool) -> bool {
    match tab {
        "★ Popular" => !entry.is_recipe && entry.essential,
        "✦ Recipes" => entry.is_recipe,
        "Files" => !entry.is_recipe && entry.category == "Files",
        "Text" => !entry.is_recipe && entry.category == "Text",
        "System" => !entry.is_recipe && matches!(entry.category.as_str(), "System" | "Desktop"),
        "All" => {
            if pipe_mode {
                true
            } else {
                !entry.is_recipe
            }
        }
        _ => true,
    }
}

pub fn filter_pick_rows(
    entries: &[MenuEntry],
    tabs: &[&str],
    tab_idx: usize,
    search: &str,
    show_all: bool,
    mode: &CmdMode,
) -> PickFilterResult {
    let pipe_mode = matches!(mode, CmdMode::Pipe);
    let q = search.trim();
    let tab = tabs.get(tab_idx).copied().unwrap_or("★ Popular");

    if q.is_empty() {
        if !pipe_mode && tab == "✦ Guided" {
            let total = WALKTHROUGHS.len();
            let cap = if show_all { total } else { TOP_DISCLOSURE.min(total) };
            let rows = (0..cap).map(PickRow::Walkthrough).collect();
            return PickFilterResult {
                rows,
                total_matches: total,
                has_show_more: cap < total,
                cross_tab_search: false,
            };
        }
        if !pipe_mode && tab == "✦ Ask AI" {
            let rows = AI_EXAMPLES.iter().map(|&ex| PickRow::AiExample(ex)).collect();
            return PickFilterResult {
                rows,
                total_matches: AI_EXAMPLES.len(),
                has_show_more: false,
                cross_tab_search: false,
            };
        }

        let mut all: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| matches_tab(e, tab, pipe_mode))
            .map(|(i, _)| i)
            .collect();
        let total = all.len();
        let cap = if tab == "All" || show_all {
            total
        } else {
            TOP_DISCLOSURE.min(total)
        };
        let has_show_more = cap < total;
        all.truncate(cap);
        return PickFilterResult {
            rows: all.into_iter().map(PickRow::Command).collect(),
            total_matches: total,
            has_show_more,
            cross_tab_search: false,
        };
    }

    // Unified typo-tolerant fuzzy search across Guided Walkthroughs + Commands (+ Ask AI option)
    let mut ranked: Vec<(u32, usize, PickRow)> = Vec::new();
    let prefer_guided = q.contains(' ');

    if !pipe_mode {
        for (wi, wt) in WALKTHROUGHS.iter().enumerate() {
            if let Some(mut score) = fuzzy_match_score(q, wt.title, wt.preview_cmd, wt.keywords) {
                if prefer_guided && score >= 8 {
                    score = score.saturating_sub(6);
                }
                ranked.push((score + 4, wi, PickRow::Walkthrough(wi)));
            }
        }
    }

    for (ci, e) in entries.iter().enumerate() {
        let kw = if e.is_recipe { "recipe" } else { e.category.as_str() };
        if let Some(mut score) = fuzzy_match_score(q, &e.insert, &e.desc, kw) {
            if !e.essential {
                score += 6;
            }
            if e.is_recipe {
                score += 3;
            }
            ranked.push((score, WALKTHROUGHS.len() + ci, PickRow::Command(ci)));
        }
    }

    ranked.sort_by_key(|(s, ord, _)| (*s, *ord));
    let total_local = ranked.len();
    let cap = if show_all { 60 } else { 14 };
    let mut rows: Vec<PickRow> = ranked.into_iter().take(cap).map(|(_, _, r)| r).collect();
    if !pipe_mode {
        rows.push(PickRow::AskAi(q.to_string()));
    }
    PickFilterResult {
        rows,
        total_matches: total_local,
        has_show_more: false,
        cross_tab_search: true,
    }
}

pub fn filter_option_items(
    items: &[OptionItem],
    search: &str,
    show_all: bool,
    allow_top_cap: bool,
) -> ListFilterResult {
    let q = search.trim();
    if q.is_empty() {
        let total = items.len();
        let cap = if !allow_top_cap || show_all {
            total
        } else {
            TOP_DISCLOSURE.min(total)
        };
        return ListFilterResult {
            indices: (0..cap).collect(),
            total_matches: total,
            has_show_more: cap < total,
        };
    }

    let mut scored: Vec<(u32, usize)> = Vec::new();
    for (idx, it) in items.iter().enumerate() {
        if let Some(sc) = fuzzy_match_score(q, &it.label, &it.desc, &it.insert) {
            scored.push((sc, idx));
        }
    }
    scored.sort_by_key(|&(s, i)| (s, i));
    let total = scored.len();
    ListFilterResult {
        indices: scored.into_iter().map(|(_, i)| i).collect(),
        total_matches: total,
        has_show_more: false,
    }
}

pub fn build_hub_cards(state: &DaemonState) -> Vec<HubCard> {
    let mut cards = Vec::new();
    if state.target_count > 0 {
        cards.push(HubCard {
            kind: HubCardKind::Target,
            icon: "◎",
            title: format!("Pick {} ({})", state.target_label, state.target_count),
            subtitle: "Saved servers, services, or targets".to_string(),
        });
    }
    if state.flag_count > 0 {
        cards.push(HubCard {
            kind: HubCardKind::Flags,
            icon: "⚑",
            title: format!("Add Options ({})", state.flag_count),
            subtitle: "Top 6 common flags shown first".to_string(),
        });
    }
    cards.push(HubCard {
        kind: HubCardKind::Arg,
        icon: "✎",
        title: "Add File or Text".to_string(),
        subtitle: "Pick local file or type value".to_string(),
    });
    if state.can_pipe {
        cards.push(HubCard {
            kind: HubCardKind::Pipe,
            icon: "│",
            title: "Pipe Into Command ( | )".to_string(),
            subtitle: "Filter, sort, count, or copy".to_string(),
        });
    }
    if !state.has_redir {
        cards.push(HubCard {
            kind: HubCardKind::ChainSave,
            icon: "+",
            title: "Chain or Save ( &&  > )".to_string(),
            subtitle: "Run next step or write file".to_string(),
        });
    }
    cards
}

pub fn list_dir_files(cwd: &str, preferred_exts: &[&str]) -> Vec<FileEntry> {
    let mut matching = Vec::new();
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    let Ok(rd) = fs::read_dir(Path::new(cwd)) else {
        return Vec::new();
    };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.is_empty() {
            continue;
        }
        let is_dir = entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
        let item = FileEntry { name, is_dir };
        if !is_dir && !preferred_exts.is_empty() {
            let nl = item.name.to_ascii_lowercase();
            if preferred_exts.iter().any(|ext| nl.ends_with(ext)) {
                matching.push(item);
                continue;
            }
        }
        if is_dir {
            dirs.push(item);
        } else {
            files.push(item);
        }
    }
    let sort_fn = |a: &FileEntry, b: &FileEntry| {
        let a_dot = a.name.starts_with('.');
        let b_dot = b.name.starts_with('.');
        a_dot
            .cmp(&b_dot)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    };
    matching.sort_by(sort_fn);
    dirs.sort_by(sort_fn);
    files.sort_by(sort_fn);
    matching.extend(dirs);
    matching.extend(files);
    matching
}

pub fn filter_file_entries(entries: &[FileEntry], search: &str, show_all: bool) -> ListFilterResult {
    let q = search.trim();
    if q.is_empty() {
        let total = entries.len();
        let cap = if show_all { total } else { TOP_DISCLOSURE.min(total) };
        return ListFilterResult {
            indices: (0..cap).collect(),
            total_matches: total,
            has_show_more: cap < total,
        };
    }
    let mut scored: Vec<(u32, usize)> = Vec::new();
    for (idx, e) in entries.iter().enumerate() {
        if let Some(sc) = fuzzy_match_score(q, &e.name, "", "") {
            scored.push((sc, idx));
        }
    }
    scored.sort_by_key(|&(s, i)| (s, i));
    let total = scored.len();
    ListFilterResult {
        indices: scored.into_iter().map(|(_, i)| i).collect(),
        total_matches: total,
        has_show_more: false,
    }
}

pub fn shell_quote_arg(s: &str) -> String {
    let cleaned = sanitize_command_line(s);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return "''".to_string();
    }
    if trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2 {
        let inner = &trimmed[1..trimmed.len() - 1];
        if !inner.contains('\'') {
            return trimmed.to_string();
        }
    }
    if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        let inner = &trimmed[1..trimmed.len() - 1];
        if !inner
            .chars()
            .any(|c| matches!(c, '"' | '$' | '`' | '\\' | '!'))
        {
            return trimmed.to_string();
        }
    }
    if trimmed == "~" || trimmed.starts_with("~/") {
        let rest = &trimmed[1..];
        let safe_tilde = rest.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '@' | ':')
        });
        if safe_tilde {
            return trimmed.to_string();
        }
    }
    let safe = trimmed.chars().all(|c| {
        c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '~' | '@' | ':' | '=' | '+' | ',')
    });
    if safe {
        trimmed.to_string()
    } else {
        format!("'{}'", trimmed.replace('\'', "'\\''"))
    }
}

pub fn parse_menu_tsv(raw: &str) -> Vec<MenuEntry> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let mut parts = line.splitn(5, '\t');
        let kind = parts.next().unwrap_or("");
        let insert = parts.next().unwrap_or("");
        let category = parts.next().unwrap_or("All");
        let desc = parts.next().unwrap_or("");
        let ess = parts.next().unwrap_or("0") == "1";
        if insert.is_empty() {
            continue;
        }
        out.push(MenuEntry {
            is_recipe: kind == "recipe",
            insert: insert.to_string(),
            category: category.to_string(),
            desc: desc.to_string(),
            essential: ess,
        });
    }
    out
}

pub fn parse_items_tsv(raw: &str) -> Vec<OptionItem> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let mut parts = line.splitn(5, '\t');
        let insert = parts.next().unwrap_or("");
        let label = parts.next().unwrap_or(insert);
        let desc = parts.next().unwrap_or("");
        let takes_val = parts.next().unwrap_or("0") == "1";
        let vals_csv = parts.next().unwrap_or("");
        if insert.is_empty() {
            continue;
        }
        let values = vals_csv
            .split('|')
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .collect();
        out.push(OptionItem {
            insert: insert.to_string(),
            label: label.to_string(),
            desc: desc.to_string(),
            takes_value: takes_val,
            values,
        });
    }
    out
}

pub fn parse_state_tsv(raw: &str) -> DaemonState {
    let mut st = DaemonState::default();
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("META\t") {
            let f: Vec<&str> = rest.split('\t').collect();
            if f.len() >= 12 {
                st.is_wrapper = f[0] == "1";
                st.has_args = f[1] == "1";
                st.subcmd_count = f[2].parse().unwrap_or(0);
                st.target_count = f[3].parse().unwrap_or(0);
                st.target_label = f[4].to_string();
                st.flag_count = f[5].parse().unwrap_or(0);
                st.can_pipe = f[6] == "1";
                st.has_redir = f[7] == "1";
                st.pending_kind = f[8].to_string();
                st.pending_flag = f[9].to_string();
                st.pending_hint = f[10].to_string();
                st.pending_desc = f[11].to_string();
            }
        } else if let Some(exp) = line.strip_prefix("EXPLAIN\t") {
            st.explain = exp.to_string();
        } else if let Some(saf) = line.strip_prefix("SAFETY\t") {
            st.safety = saf.to_string();
        }
    }
    st
}

#[derive(Debug, Default)]
pub struct FlagSelection {
    pub checked: HashSet<usize>,
}

impl FlagSelection {
    pub fn toggle(&mut self, idx: usize) {
        if !self.checked.remove(&idx) {
            self.checked.insert(idx);
        }
    }

    pub fn ordered_inserts(&self, items: &[OptionItem], fallback_idx: Option<usize>) -> Vec<String> {
        if self.checked.is_empty() {
            return fallback_idx
                .and_then(|i| items.get(i))
                .map(|it| vec![it.insert.clone()])
                .unwrap_or_default();
        }
        items
            .iter()
            .enumerate()
            .filter(|(i, _)| self.checked.contains(i))
            .map(|(_, it)| it.insert.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_shell_quote_arg_and_filter() {
        assert_eq!(shell_quote_arg("file.txt"), "file.txt");
        assert_eq!(shell_quote_arg("~/Downloads"), "~/Downloads");
        assert_eq!(shell_quote_arg("my file.txt"), "'my file.txt'");
        assert_eq!(shell_quote_arg("can't"), "'can'\\''t'");
        assert_eq!(shell_quote_arg("'quoted'"), "'quoted'");
        assert_eq!(shell_quote_arg("\"safe text\""), "\"safe text\"");
        assert_eq!(shell_quote_arg("'a'; id; '"), "''\\''a'\\''; id; '\\'''");
        assert_eq!(shell_quote_arg("\"$(id)\""), "'\"$(id)\"'");
        assert_eq!(shell_quote_arg("\"`id`\""), "'\"`id`\"'");
        assert_eq!(shell_quote_arg("\"a!b\""), "'\"a!b\"'");
        assert_eq!(shell_quote_arg("foo\nbar\x1b[31m"), "'foo bar'");

        let entries = vec![
            MenuEntry {
                is_recipe: false,
                insert: "ls".into(),
                category: "Files".into(),
                desc: "List files".into(),
                essential: true,
            },
            MenuEntry {
                is_recipe: false,
                insert: "lsblk".into(),
                category: "System".into(),
                desc: "List disks & drives".into(),
                essential: false,
            },
        ];

        let pop = filter_pick_rows(&entries, NORMAL_TABS, 0, "", false, &CmdMode::Root);
        assert_eq!(pop.rows, vec![PickRow::Command(0)]);

        let found = filter_pick_rows(&entries, NORMAL_TABS, 0, "lsblk", false, &CmdMode::Root);
        assert!(found.cross_tab_search);
        assert!(found.rows.contains(&PickRow::Command(1)));
        assert!(found.rows.contains(&PickRow::AskAi("lsblk".into())));
    }
}
