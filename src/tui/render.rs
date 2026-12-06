use crate::model::{is_bidi_char, strip_ansi_escapes};
use crate::tui::ai::AiStatus;
use crate::tui::state::{
    build_hub_cards, filter_file_entries, filter_option_items, filter_pick_rows, simplify_desc,
    tabs_for_mode, CmdMode, DaemonState, FileEntry, FinishBtn, FlagSelection, HitAction, HitBox,
    MenuEntry, OptionItem, PickRow, View, AI_EXAMPLES,
};
use crate::tui::walkthroughs::{build_preview, StepKind, WALKTHROUGHS};

pub struct RenderParams<'a> {
    pub cols: u16,
    pub rows: u16,
    pub view: &'a View,
    pub current_cmd: &'a str,
    pub can_undo: bool,
    pub confirming_run: bool,
    pub daemon: &'a DaemonState,
    pub tab_idx: usize,
    pub search: &'a str,
    pub show_all: bool,
    pub cursor: usize,
    pub scroll: usize,
    pub focus_finish: Option<FinishBtn>,
    pub menu_entries: &'a [MenuEntry],
    pub option_items: &'a [OptionItem],
    pub file_entries: &'a [FileEntry],
    pub flag_sel: &'a FlagSelection,
    pub cwd: &'a str,
    pub ai_status: &'a AiStatus,
    pub ai_badge: &'a str,
}

pub struct RenderedFrame {
    pub ansi: String,
    pub hitboxes: Vec<HitBox>,
    pub list_row_count: usize,
    pub has_show_more: bool,
    pub max_visible_rows: usize,
}

fn clean_text(s: &str) -> String {
    let stripped = strip_ansi_escapes(s, false);
    let mut out = String::with_capacity(stripped.len());
    for ch in stripped.chars() {
        if is_bidi_char(ch) {
            continue;
        }
        if matches!(ch, '\t' | '\n' | '\r' | '\u{0085}' | '\u{2028}' | '\u{2029}') {
            out.push(' ');
        } else if !ch.is_control() {
            out.push(ch);
        }
    }
    out
}

fn trunc_chars(s: &str, max_w: usize) -> String {
    if max_w == 0 {
        return String::new();
    }
    let clean = clean_text(s);
    let count = clean.chars().count();
    if count <= max_w {
        return clean;
    }
    if max_w == 1 {
        return "…".to_string();
    }
    let mut out: String = clean.chars().take(max_w - 1).collect();
    out.push('…');
    out
}

fn pad_right(s: &str, width: usize) -> String {
    let clean = trunc_chars(s, width);
    let len = clean.chars().count();
    if len >= width {
        clean
    } else {
        let mut out = String::with_capacity(clean.len() + (width - len));
        out.push_str(&clean);
        for _ in 0..(width - len) {
            out.push(' ');
        }
        out
    }
}

fn push_line(out: &mut String, row: u16, col: u16, text: &str) {
    out.push_str(&format!("\x1b[{row};{col}H{text}\x1b[K"));
}

fn draw_box_border_top(out: &mut String, row: u16, left: u16, box_w: u16, label: &str) {
    let inner = box_w.saturating_sub(2) as usize;
    out.push_str(&format!("\x1b[{row};{left}H\x1b[2m╭"));
    let lbl = if label.is_empty() {
        String::new()
    } else {
        format!(" {} ", trunc_chars(label, inner.saturating_sub(4)))
    };
    let lbl_w = lbl.chars().count();
    if lbl_w > 0 && inner > lbl_w + 2 {
        out.push_str("─\x1b[0m\x1b[1;36m");
        out.push_str(&lbl);
        out.push_str("\x1b[0m\x1b[2m");
        for _ in 0..(inner - 1 - lbl_w) {
            out.push('─');
        }
    } else {
        for _ in 0..inner {
            out.push('─');
        }
    }
    out.push_str("╮\x1b[0m\x1b[K");
}

fn draw_box_border_bot(out: &mut String, row: u16, left: u16, box_w: u16) {
    let inner = box_w.saturating_sub(2) as usize;
    out.push_str(&format!("\x1b[{row};{left}H\x1b[2m╰"));
    for _ in 0..inner {
        out.push('─');
    }
    out.push_str("╯\x1b[0m\x1b[K");
}

fn draw_box_row(out: &mut String, row: u16, left: u16, box_w: u16, body: &str) {
    let right_col = left + box_w - 1;
    out.push_str(&format!(
        "\x1b[{row};{left}H\x1b[K\x1b[2m│\x1b[0m {body}\x1b[{row};{right_col}H\x1b[2m│\x1b[0m"
    ));
}

fn format_command_pills(cmd: &str, max_w: usize) -> String {
    let trimmed = clean_text(cmd);
    if trimmed.trim().is_empty() {
        return "\x1b[2mPick a task, command, or press Ctrl+A to ask AI...\x1b[0m".to_string();
    }

    let words: Vec<&str> = trimmed.split_whitespace().collect();
    let mut rendered = String::new();
    let mut used = 0usize;
    let mut expect_cmd = true;

    for (idx, tok) in words.iter().enumerate() {
        let tok_w = tok.chars().count();
        let add_w = tok_w + if idx > 0 { 1 } else { 0 };
        if used + add_w >= max_w {
            if used < max_w {
                rendered.push('…');
            }
            break;
        }
        if idx > 0 {
            rendered.push(' ');
        }
        used += add_w;

        if matches!(*tok, "|" | "&&" | "||" | ">" | ">>") {
            rendered.push_str(&format!("\x1b[1;33m{tok}\x1b[0m"));
            expect_cmd = !matches!(*tok, ">" | ">>");
        } else if expect_cmd {
            rendered.push_str(&format!("\x1b[1;36m{tok}\x1b[0m"));
            if *tok != "sudo" {
                expect_cmd = false;
            }
        } else if tok.starts_with('-') {
            rendered.push_str(&format!("\x1b[1;34m{tok}\x1b[0m"));
        } else {
            rendered.push_str(&format!("\x1b[1;37m{tok}\x1b[0m"));
        }
    }
    rendered
}

pub fn render_frame(p: &RenderParams<'_>) -> RenderedFrame {
    let cols = p.cols.max(60);
    let rows = p.rows.max(18);
    let box_w = cols.saturating_sub(2).min(112);
    let left = (cols.saturating_sub(box_w) / 2) + 1;
    let inner_w = box_w.saturating_sub(4) as usize;

    let mut out = String::with_capacity(8192);
    let mut hitboxes: Vec<HitBox> = Vec::new();

    for r in 1..=rows {
        out.push_str(&format!("\x1b[{r};1H\x1b[K"));
    }

    // Command displayed in pinned Command Bar (real command or walkthrough live preview)
    let preview_holder: String;
    let display_cmd: &str = match p.view {
        View::Walkthrough {
            wt_idx,
            answers,
            ..
        } if p.current_cmd.is_empty() => {
            preview_holder = build_preview(&WALKTHROUGHS[*wt_idx], answers);
            &preview_holder
        }
        _ => p.current_cmd,
    };
    let has_real_cmd = !p.current_cmd.trim().is_empty();
    let has_bar_cmd = !display_cmd.trim().is_empty();

    // Row 1: Calm top title bar
    let step_badge = match p.view {
        View::PickCmd { mode: CmdMode::Pipe } => "Pipe Into Next Command",
        View::PickCmd { mode: CmdMode::SudoWrap } => "Run as Admin (sudo)",
        View::PickCmd { mode: CmdMode::And } => "Chain After Success (&&)",
        View::PickCmd { mode: CmdMode::Or } => "Chain Fallback (||)",
        View::PickCmd { mode: CmdMode::Root } => "Pick Task or Command",
        View::PickSubcmd => "Pick Action",
        View::Hub => "Builder · Customize",
        View::PickFlags => "Pick Options",
        View::PickValue => "Pick Value",
        View::PickTarget => "Pick Target",
        View::PickArg { redir_op: Some(_) } => "Save Output To File",
        View::PickArg { redir_op: None } => "Add File or Value",
        View::PickChain => "Chain or Save",
        View::Walkthrough {
            wt_idx, step_idx, ..
        } => {
            let total = WALKTHROUGHS[*wt_idx].steps.len();
            if *step_idx < total {
                "Guided Walkthrough"
            } else {
                "Guided"
            }
        }
        View::AskAi => "Ask AI",
    };
    let short_cwd = trunc_chars(p.cwd, (inner_w / 3).max(16));
    let title_l = format!("\x1b[1;36mzsh-suggestd\x1b[0m  \x1b[2m{step_badge}\x1b[0m");
    let plain_l_len = "zsh-suggestd  ".len() + step_badge.chars().count();
    let cwd_len = short_cwd.chars().count();
    let gap = box_w
        .saturating_sub((plain_l_len + cwd_len) as u16)
        .max(1) as usize;
    push_line(
        &mut out,
        1,
        left,
        &format!("{title_l}{}\x1b[2m{short_cwd}\x1b[0m", " ".repeat(gap)),
    );

    // Rows 2..=5: Pinned Command Bar
    let mut r = 2u16;
    draw_box_border_top(&mut out, r, left, box_w, "Your Command");
    r += 1;

    let undo_btn = if p.can_undo { "[ ↶ Undo ]" } else { "" };
    let clear_btn = if has_real_cmd { "[ ✕ Clear ]" } else { "" };
    let btns_w = undo_btn.chars().count()
        + if p.can_undo && has_real_cmd { 1 } else { 0 }
        + clear_btn.chars().count();
    let cmd_avail = inner_w.saturating_sub(btns_w + 4).max(20);
    let pills = format_command_pills(display_cmd, cmd_avail);

    let right_col = left + box_w - 1;
    out.push_str(&format!(
        "\x1b[{r};{left}H\x1b[K\x1b[2m│\x1b[0m \x1b[1;32m$\x1b[0m  {pills}"
    ));
    if has_real_cmd {
        let mut btn_col = right_col.saturating_sub(btns_w as u16 + 1);
        if p.can_undo {
            let w = undo_btn.chars().count() as u16;
            out.push_str(&format!("\x1b[{r};{btn_col}H\x1b[2m{undo_btn}\x1b[0m"));
            hitboxes.push(HitBox {
                row: r,
                col_start: btn_col,
                col_end: btn_col + w - 1,
                action: HitAction::Undo,
            });
            btn_col += w + 1;
        }
        let w_clr = clear_btn.chars().count() as u16;
        out.push_str(&format!("\x1b[{r};{btn_col}H\x1b[31m{clear_btn}\x1b[0m"));
        hitboxes.push(HitBox {
            row: r,
            col_start: btn_col,
            col_end: btn_col + w_clr - 1,
            action: HitAction::Clear,
        });
    }
    out.push_str(&format!("\x1b[{r};{right_col}H\x1b[2m│\x1b[0m"));
    r += 1;

    let explain_txt = match p.view {
        View::Walkthrough { wt_idx, .. } if !has_real_cmd => {
            format!("Preview: {}", WALKTHROUGHS[*wt_idx].title)
        }
        _ if !has_bar_cmd => {
            "Type what you want to do (typos OK), pick a Guided task, or press Ctrl+A for AI."
                .to_string()
        }
        _ if matches!(p.view, View::AskAi) => match p.ai_status {
            AiStatus::Ready(res) => res.summary.clone(),
            _ => p.daemon.explain.clone(),
        },
        _ if !p.daemon.explain.is_empty() => p.daemon.explain.clone(),
        _ => "Ready to run or customize below.".to_string(),
    };
    let explain_fmt = format!(
        "\x1b[2m   {}\x1b[0m",
        trunc_chars(&explain_txt, inner_w.saturating_sub(3))
    );
    draw_box_row(&mut out, r, left, box_w, &explain_fmt);
    r += 1;
    draw_box_border_bot(&mut out, r, left, box_w);
    r += 1;

    if has_real_cmd && !p.daemon.safety.is_empty() {
        let warn_txt = trunc_chars(&p.daemon.safety, inner_w.saturating_sub(4));
        push_line(
            &mut out,
            r,
            left + 1,
            &format!("\x1b[1;33m⚠  {warn_txt}\x1b[0m"),
        );
        r += 1;
    }

    let bottom_reserve: u16 = if has_real_cmd { 4 } else { 1 };
    let ws_top = r + 1;
    let ws_bot = rows.saturating_sub(bottom_reserve + 1);

    let list_row_count: usize;
    let mut has_show_more = false;
    let mut max_visible_rows = 6usize;

    match p.view {
        View::PickCmd { mode } => {
            let pipe_mode = matches!(mode, CmdMode::Pipe);
            let tabs = tabs_for_mode(pipe_mode);
            let show_back = !matches!(mode, CmdMode::Root);
            let back_lbl = "[ ← Back ]";
            let back_w = if show_back {
                back_lbl.chars().count() as u16 + 1
            } else {
                0
            };

            let mut tx = left;
            out.push_str(&format!("\x1b[{ws_top};{left}H\x1b[K"));
            for (i, tab) in tabs.iter().enumerate() {
                let pill = format!(" {tab} ");
                let pw = pill.chars().count() as u16;
                if tx + pw + back_w > left + box_w {
                    break;
                }
                if i == p.tab_idx && p.search.trim().is_empty() {
                    out.push_str(&format!("\x1b[{ws_top};{tx}H\x1b[1;30;46m{pill}\x1b[0m"));
                } else {
                    out.push_str(&format!("\x1b[{ws_top};{tx}H\x1b[2m{pill}\x1b[0m"));
                }
                hitboxes.push(HitBox {
                    row: ws_top,
                    col_start: tx,
                    col_end: tx + pw - 1,
                    action: HitAction::Tab(i),
                });
                tx += pw + 1;
            }
            if show_back {
                let back_col = left + box_w - back_lbl.chars().count() as u16;
                out.push_str(&format!("\x1b[{ws_top};{back_col}H\x1b[2m{back_lbl}\x1b[0m"));
                hitboxes.push(HitBox {
                    row: ws_top,
                    col_start: back_col,
                    col_end: left + box_w - 1,
                    action: HitAction::Back,
                });
            }

            let res = filter_pick_rows(
                p.menu_entries,
                tabs,
                p.tab_idx,
                p.search,
                p.show_all,
                mode,
            );
            list_row_count = res.rows.len();
            has_show_more = res.has_show_more;

            let search_row = ws_top + 2;
            let active_tab_name = tabs.get(p.tab_idx).copied().unwrap_or("★ Popular");
            let scope_badge = if res.cross_tab_search {
                format!("{} matches", res.total_matches)
            } else if !pipe_mode && active_tab_name == "✦ Ask AI" {
                "Ctrl+A".to_string()
            } else if res.has_show_more {
                format!("top {} of {}", res.rows.len(), res.total_matches)
            } else {
                format!("{} shown", res.rows.len())
            };
            draw_search_bar(
                &mut out,
                search_row,
                left,
                box_w,
                p.search,
                if pipe_mode {
                    "Type what to do with output (sort, count, copy, json)..."
                } else {
                    "Type command or goal (e.g. \"unzip\", \"big files\", \"kil port\")..."
                },
                &scope_badge,
            );

            let list_start = search_row + 2;
            max_visible_rows = ws_bot.saturating_sub(list_start) as usize + 1;
            let max_items = max_visible_rows.max(1);
            let vis_slots = if has_show_more && res.rows.len() >= max_items {
                max_items.saturating_sub(1)
            } else {
                max_items
            };
            let start = p.scroll.min(res.rows.len().saturating_sub(vis_slots));
            let end = (start + vis_slots).min(res.rows.len());

            for (offset, pick_row) in res.rows[start..end].iter().enumerate() {
                let row_idx = start + offset;
                let row_y = list_start + offset as u16;
                if row_y > ws_bot {
                    break;
                }
                let selected = p.focus_finish.is_none() && p.cursor == row_idx;
                let line = match pick_row {
                    PickRow::Walkthrough(wi) => {
                        render_walkthrough_row(&WALKTHROUGHS[*wi], selected, inner_w + 2)
                    }
                    PickRow::Command(ci) => {
                        let entry = &p.menu_entries[*ci];
                        let recipes_first =
                            p.search.trim().is_empty() && active_tab_name == "✦ Recipes";
                        render_menu_row(entry, recipes_first, selected, inner_w + 2)
                    }
                    PickRow::AskAi(query) => render_ai_row(query, selected, inner_w + 2),
                    PickRow::AiExample(ex) => render_ai_example_row(ex, selected, inner_w + 2),
                };
                push_line(&mut out, row_y, left, &line);
                hitboxes.push(HitBox {
                    row: row_y,
                    col_start: left,
                    col_end: left + box_w - 1,
                    action: HitAction::Row(row_idx),
                });
            }

            if has_show_more {
                let more_y = list_start + (end - start) as u16;
                if more_y <= ws_bot {
                    let selected = p.focus_finish.is_none() && p.cursor == res.rows.len();
                    let label = format!("▾  Show all {} in {}", res.total_matches, active_tab_name);
                    push_line(
                        &mut out,
                        more_y,
                        left,
                        &render_action_link(&label, selected, inner_w + 2),
                    );
                    hitboxes.push(HitBox {
                        row: more_y,
                        col_start: left,
                        col_end: left + box_w - 1,
                        action: HitAction::ShowAll,
                    });
                }
            }
        }

        View::Walkthrough {
            wt_idx, step_idx, ..
        } => {
            let wt = &WALKTHROUGHS[*wt_idx];
            let step = &wt.steps[*step_idx];
            let total_steps = wt.steps.len();

            let header = format!(
                "\x1b[1;32m✦  {}\x1b[0m  \x1b[2mStep {} of {}\x1b[0m",
                clean_text(wt.title),
                step_idx + 1,
                total_steps
            );
            let back_lbl = "[ ← Back ]";
            let back_col = left + box_w - back_lbl.chars().count() as u16;
            push_line(&mut out, ws_top, left, &header);
            out.push_str(&format!("\x1b[{ws_top};{back_col}H\x1b[2m{back_lbl}\x1b[0m"));
            hitboxes.push(HitBox {
                row: ws_top,
                col_start: back_col,
                col_end: left + box_w - 1,
                action: HitAction::Back,
            });

            let q_row = ws_top + 1;
            push_line(
                &mut out,
                q_row,
                left,
                &format!("\x1b[1m{}\x1b[0m", trunc_chars(step.question, inner_w)),
            );

            let search_row = q_row + 2;
            let typed = p.search.trim();
            let has_typed = !typed.is_empty();

            match step.kind {
                StepKind::FreeText {
                    placeholder,
                    default,
                } => {
                    let badge = if has_typed {
                        "Enter confirms".to_string()
                    } else {
                        format!("Enter = {default}")
                    };
                    draw_search_bar(
                        &mut out,
                        search_row,
                        left,
                        box_w,
                        p.search,
                        placeholder,
                        &badge,
                    );
                    list_row_count = 1;
                    let list_start = search_row + 2;
                    max_visible_rows = 1;
                    if list_start <= ws_bot {
                        let val_preview = if has_typed { typed } else { default };
                        let pill = format!(" ✓ Use: \"{}\" ", trunc_chars(val_preview, 44));
                        let pw = pill.chars().count() as u16;
                        push_line(
                            &mut out,
                            list_start,
                            left,
                            &format!("\x1b[1;36m▶ \x1b[1;30;42m{pill}\x1b[0m  \x1b[2m(press Enter or click)\x1b[0m"),
                        );
                        hitboxes.push(HitBox {
                            row: list_start,
                            col_start: left,
                            col_end: (left + pw + 2).min(left + box_w - 1),
                            action: HitAction::UseTypedArg,
                        });
                    }
                }
                StepKind::Choices(opts) => {
                    let row_offset = usize::from(has_typed);
                    let mut filtered_opts: Vec<usize> = Vec::new();
                    for (idx, (val, lbl)) in opts.iter().enumerate() {
                        if !has_typed
                            || val.to_ascii_lowercase().contains(&typed.to_ascii_lowercase())
                            || lbl.to_ascii_lowercase().contains(&typed.to_ascii_lowercase())
                        {
                            filtered_opts.push(idx);
                        }
                    }
                    list_row_count = filtered_opts.len() + row_offset;
                    draw_search_bar(
                        &mut out,
                        search_row,
                        left,
                        box_w,
                        p.search,
                        "Pick an option below, or type a custom value...",
                        if has_typed { "custom" } else { "choices" },
                    );
                    let mut list_start = search_row + 2;
                    if has_typed && list_start <= ws_bot {
                        let sel = p.cursor == 0;
                        let ptr = if sel { "\x1b[1;36m▶ " } else { "  " };
                        let st = if sel { "\x1b[1;30;43m" } else { "\x1b[33m" };
                        let pill = format!(" ✎ Use custom: \"{}\" ", trunc_chars(typed, 40));
                        let pw = pill.chars().count() as u16;
                        push_line(
                            &mut out,
                            list_start,
                            left,
                            &format!("{ptr}{st}{pill}\x1b[0m"),
                        );
                        hitboxes.push(HitBox {
                            row: list_start,
                            col_start: left,
                            col_end: (left + pw + 2).min(left + box_w - 1),
                            action: HitAction::UseTypedArg,
                        });
                        list_start += 2;
                    }
                    max_visible_rows = ws_bot.saturating_sub(list_start) as usize + 1;
                    for (pos, &oi) in filtered_opts.iter().enumerate() {
                        let ridx = row_offset + pos;
                        let ry = list_start + pos as u16;
                        if ry > ws_bot {
                            break;
                        }
                        let (val, lbl) = opts[oi];
                        let sel = p.cursor == ridx;
                        let ptr = if sel { "\x1b[1;36m▶ " } else { "  " };
                        let bg = if sel { "\x1b[100m" } else { "" };
                        let vw = 18usize.min(inner_w / 3);
                        let lw = inner_w.saturating_sub(vw + 5);
                        push_line(
                            &mut out,
                            ry,
                            left,
                            &format!(
                                "{bg}{ptr}\x1b[1;37m{}\x1b[0m{bg}  \x1b[1;32m{}\x1b[0m",
                                pad_right(lbl, lw),
                                pad_right(val, vw)
                            ),
                        );
                        hitboxes.push(HitBox {
                            row: ry,
                            col_start: left,
                            col_end: left + box_w - 1,
                            action: HitAction::Row(ridx),
                        });
                    }
                }
                StepKind::LocalFiles { .. } => {
                    let res = filter_file_entries(p.file_entries, p.search, p.show_all);
                    let row_offset = usize::from(has_typed);
                    list_row_count = res.indices.len() + row_offset;
                    has_show_more = res.has_show_more;
                    let badge = if has_typed {
                        "Enter uses typed".to_string()
                    } else if res.has_show_more {
                        format!("top {} of {}", res.indices.len(), res.total_matches)
                    } else {
                        format!("{} items", res.indices.len())
                    };
                    draw_search_bar(
                        &mut out,
                        search_row,
                        left,
                        box_w,
                        p.search,
                        "Type a file/path or pick from below...",
                        &badge,
                    );
                    let mut list_start = search_row + 2;
                    if has_typed && list_start < ws_bot {
                        let sel = p.cursor == 0;
                        let ptr = if sel { "\x1b[1;36m▶ " } else { "  " };
                        let st = if sel { "\x1b[1;30;43m" } else { "\x1b[33m" };
                        let pill = format!(" ✎ Use path: \"{}\" ", trunc_chars(typed, 40));
                        let pw = pill.chars().count() as u16;
                        push_line(
                            &mut out,
                            list_start,
                            left,
                            &format!("{ptr}{st}{pill}\x1b[0m"),
                        );
                        hitboxes.push(HitBox {
                            row: list_start,
                            col_start: left,
                            col_end: (left + pw + 2).min(left + box_w - 1),
                            action: HitAction::UseTypedArg,
                        });
                        list_start += 2;
                    }
                    max_visible_rows = ws_bot.saturating_sub(list_start) as usize + 1;
                    let vis_slots = if has_show_more && res.indices.len() >= max_visible_rows.max(1) {
                        max_visible_rows.saturating_sub(1).max(1)
                    } else {
                        max_visible_rows.max(1)
                    };
                    let start = p.scroll.min(res.indices.len().saturating_sub(vis_slots));
                    let end = (start + vis_slots).min(res.indices.len());
                    for (offset, &fidx) in res.indices[start..end].iter().enumerate() {
                        let ridx = row_offset + start + offset;
                        let ry = list_start + offset as u16;
                        if ry > ws_bot {
                            break;
                        }
                        let fe = &p.file_entries[fidx];
                        let sel = p.cursor == ridx;
                        let ptr = if sel { "\x1b[1;36m▶ " } else { "  " };
                        let bg = if sel { "\x1b[100m" } else { "" };
                        let col = if fe.is_dir { "\x1b[1;34m" } else { "\x1b[0m" };
                        let suffix = if fe.is_dir { "/" } else { "" };
                        let label = format!("{}{suffix}", fe.name);
                        let kind_n = if fe.is_dir { "folder" } else { "file" };
                        push_line(
                            &mut out,
                            ry,
                            left,
                            &format!(
                                "{bg}{ptr}{col}{}\x1b[0m{bg}  \x1b[2m{kind_n:<6}\x1b[0m",
                                pad_right(&label, inner_w.saturating_sub(12))
                            ),
                        );
                        hitboxes.push(HitBox {
                            row: ry,
                            col_start: left,
                            col_end: left + box_w - 1,
                            action: HitAction::Row(ridx),
                        });
                    }
                    if has_show_more {
                        let more_y = list_start + (end - start) as u16;
                        if more_y <= ws_bot {
                            let sel = p.cursor == list_row_count;
                            let lbl = format!("▾  Show all {} files", res.total_matches);
                            push_line(
                                &mut out,
                                more_y,
                                left,
                                &render_action_link(&lbl, sel, inner_w + 2),
                            );
                            hitboxes.push(HitBox {
                                row: more_y,
                                col_start: left,
                                col_end: left + box_w - 1,
                                action: HitAction::ShowAll,
                            });
                        }
                    }
                }
                StepKind::DaemonTargets { .. } => {
                    let res = filter_option_items(p.option_items, p.search, p.show_all, true);
                    let row_offset = usize::from(has_typed);
                    list_row_count = res.indices.len() + row_offset;
                    has_show_more = res.has_show_more;
                    let badge = if has_typed {
                        "custom or match".to_string()
                    } else if res.has_show_more {
                        format!("top {} of {}", res.indices.len(), res.total_matches)
                    } else {
                        format!("{} found", res.indices.len())
                    };
                    draw_search_bar(
                        &mut out,
                        search_row,
                        left,
                        box_w,
                        p.search,
                        "Type a target or filter saved list...",
                        &badge,
                    );
                    let mut list_start = search_row + 2;
                    if has_typed && list_start < ws_bot {
                        let sel = p.cursor == 0;
                        let ptr = if sel { "\x1b[1;36m▶ " } else { "  " };
                        let st = if sel { "\x1b[1;30;43m" } else { "\x1b[33m" };
                        let pill = format!(" ✎ Use typed: \"{}\" ", trunc_chars(typed, 40));
                        let pw = pill.chars().count() as u16;
                        push_line(
                            &mut out,
                            list_start,
                            left,
                            &format!("{ptr}{st}{pill}\x1b[0m"),
                        );
                        hitboxes.push(HitBox {
                            row: list_start,
                            col_start: left,
                            col_end: (left + pw + 2).min(left + box_w - 1),
                            action: HitAction::UseTypedArg,
                        });
                        list_start += 2;
                    }
                    max_visible_rows = ws_bot.saturating_sub(list_start) as usize + 1;
                    let vis_slots = if has_show_more && res.indices.len() >= max_visible_rows.max(1) {
                        max_visible_rows.saturating_sub(1).max(1)
                    } else {
                        max_visible_rows.max(1)
                    };
                    let start = p.scroll.min(res.indices.len().saturating_sub(vis_slots));
                    let end = (start + vis_slots).min(res.indices.len());
                    for (offset, &iidx) in res.indices[start..end].iter().enumerate() {
                        let ridx = row_offset + start + offset;
                        let ry = list_start + offset as u16;
                        if ry > ws_bot {
                            break;
                        }
                        let it = &p.option_items[iidx];
                        let sel = p.cursor == ridx;
                        push_line(
                            &mut out,
                            ry,
                            left,
                            &render_option_row(it, false, sel, inner_w + 2),
                        );
                        hitboxes.push(HitBox {
                            row: ry,
                            col_start: left,
                            col_end: left + box_w - 1,
                            action: HitAction::Row(ridx),
                        });
                    }
                    if has_show_more {
                        let more_y = list_start + (end - start) as u16;
                        if more_y <= ws_bot {
                            let sel = p.cursor == list_row_count;
                            let lbl = format!("▾  Show all {} targets", res.total_matches);
                            push_line(
                                &mut out,
                                more_y,
                                left,
                                &render_action_link(&lbl, sel, inner_w + 2),
                            );
                            hitboxes.push(HitBox {
                                row: more_y,
                                col_start: left,
                                col_end: left + box_w - 1,
                                action: HitAction::ShowAll,
                            });
                        }
                    }
                }
            }
        }

        View::AskAi => {
            let model_tag = match p.ai_status {
                AiStatus::Loading { label, .. } => label.as_str(),
                AiStatus::Ready(res) => res.model.as_str(),
                _ => p.ai_badge,
            };
            let safe_model_tag = trunc_chars(model_tag, inner_w.saturating_sub(28).max(12));
            let back_lbl = "[ ← Commands ]";
            let back_col = left + box_w - back_lbl.chars().count() as u16;
            push_line(
                &mut out,
                ws_top,
                left,
                &format!("\x1b[1;32m✦  Ask AI\x1b[0m  \x1b[2m({safe_model_tag})\x1b[0m"),
            );
            out.push_str(&format!("\x1b[{ws_top};{back_col}H\x1b[2m{back_lbl}\x1b[0m"));
            hitboxes.push(HitBox {
                row: ws_top,
                col_start: back_col,
                col_end: left + box_w - 1,
                action: HitAction::Back,
            });

            let prompt_row = ws_top + 2;
            draw_search_bar(
                &mut out,
                prompt_row,
                left,
                box_w,
                p.search,
                "Describe what you want (e.g. \"find all pdfs bigger than 10MB\")...",
                if matches!(p.ai_status, AiStatus::Loading { .. }) {
                    "working..."
                } else {
                    "Enter asks AI"
                },
            );

            let body_row = prompt_row + 2;
            max_visible_rows = ws_bot.saturating_sub(body_row) as usize + 1;

            match p.ai_status {
                AiStatus::Unconfigured => {
                    list_row_count = 0;
                    let lines = [
                        "\x1b[1;33m✦  No AI provider detected yet\x1b[0m",
                        "\x1b[2mEverything else (fuzzy search, Guided walkthroughs, autocomplete) works 100% offline.\x1b[0m",
                        "\x1b[2mTo enable Ask AI, use any one of these:\x1b[0m",
                        "  \x1b[1;36mLocal (free):\x1b[0m   Start Ollama (`ollama serve` + `ollama pull qwen3:8b` or `llama3.2`)",
                        "  \x1b[1;36mCloud API key:\x1b[0m  Export GEMINI_API_KEY, OPENAI_API_KEY, ANTHROPIC_API_KEY, or GROQ_API_KEY",
                        "  \x1b[1;36mCustom URL:\x1b[0m     Set ZSH_SUGGESTD_AI_URL (or edit ~/.config/zsh-suggestd/config)",
                    ];
                    for (off, l) in lines.iter().enumerate() {
                        let ry = body_row + off as u16;
                        if ry <= ws_bot {
                            push_line(&mut out, ry, left, l);
                        }
                    }
                }
                AiStatus::Idle => {
                    list_row_count = AI_EXAMPLES.len();
                    if !p.search.trim().is_empty() && body_row <= ws_bot {
                        let gen_btn = " ✦ Generate Command (Enter) ";
                        let gw = gen_btn.chars().count() as u16;
                        push_line(
                            &mut out,
                            body_row,
                            left,
                            &format!("\x1b[1;30;42m{gen_btn}\x1b[0m"),
                        );
                        hitboxes.push(HitBox {
                            row: body_row,
                            col_start: left,
                            col_end: left + gw - 1,
                            action: HitAction::AiSubmit,
                        });
                    } else if body_row < ws_bot {
                        push_line(
                            &mut out,
                            body_row,
                            left,
                            "\x1b[2mExamples (click one, or type your own prompt above):\x1b[0m",
                        );
                        for (idx, ex) in AI_EXAMPLES.iter().enumerate() {
                            let ry = body_row + 1 + idx as u16;
                            if ry > ws_bot {
                                break;
                            }
                            let sel = p.focus_finish.is_none() && p.cursor == idx;
                            push_line(
                                &mut out,
                                ry,
                                left,
                                &render_ai_example_row(ex, sel, inner_w + 2),
                            );
                            hitboxes.push(HitBox {
                                row: ry,
                                col_start: left,
                                col_end: left + box_w - 1,
                                action: HitAction::Row(idx),
                            });
                        }
                    }
                }
                AiStatus::Loading { prompt, label, tick } => {
                    list_row_count = 0;
                    let frames = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
                    let sp = frames[(*tick as usize) % frames.len()];
                    push_line(
                        &mut out,
                        body_row,
                        left,
                        &format!(
                            "\x1b[1;36m{sp}  Asking {} for \"{}\"\x1b[0m  \x1b[2m(Esc cancels)\x1b[0m",
                            trunc_chars(label, 28),
                            trunc_chars(prompt, 45)
                        ),
                    );
                }
                AiStatus::Error(err) => {
                    list_row_count = 0;
                    push_line(
                        &mut out,
                        body_row,
                        left,
                        &format!("\x1b[1;31m⚠  {}\x1b[0m", trunc_chars(err, inner_w)),
                    );
                    if body_row + 2 <= ws_bot {
                        let retry_btn = " ✦ Try Again ";
                        let rw = retry_btn.chars().count() as u16;
                        push_line(
                            &mut out,
                            body_row + 2,
                            left,
                            &format!("\x1b[1;30;46m{retry_btn}\x1b[0m  \x1b[2mOr press Esc to browse commands\x1b[0m"),
                        );
                        hitboxes.push(HitBox {
                            row: body_row + 2,
                            col_start: left,
                            col_end: left + rw - 1,
                            action: HitAction::AiSubmit,
                        });
                    }
                }
                AiStatus::Ready(res) => {
                    list_row_count = 0;
                    push_line(
                        &mut out,
                        body_row,
                        left,
                        &format!(
                            "\x1b[1;32m✓  {}\x1b[0m",
                            trunc_chars(&res.summary, inner_w)
                        ),
                    );
                    let mut cur_y = body_row + 2;
                    if !res.steps.is_empty() && cur_y < ws_bot {
                        push_line(&mut out, cur_y, left, "\x1b[2mHow this works:\x1b[0m");
                        cur_y += 1;
                        for (tok, meaning) in res.steps.iter().take(5) {
                            if cur_y >= ws_bot {
                                break;
                            }
                            let tw = 24usize.min(inner_w / 3);
                            let mw = inner_w.saturating_sub(tw + 6);
                            push_line(
                                &mut out,
                                cur_y,
                                left + 2,
                                &format!(
                                    "\x1b[1;34m{}\x1b[0m  \x1b[2m{}\x1b[0m",
                                    pad_right(tok, tw),
                                    trunc_chars(meaning, mw)
                                ),
                            );
                            cur_y += 1;
                        }
                        cur_y += 1;
                    }
                    if cur_y <= ws_bot {
                        let cust_btn = " ⚑ Customize in Builder ";
                        let cw = cust_btn.chars().count() as u16;
                        let ask_btn = " ✦ Ask Another ";
                        let aw = ask_btn.chars().count() as u16;
                        push_line(
                            &mut out,
                            cur_y,
                            left,
                            &format!("\x1b[1;36m[{cust_btn}]\x1b[0m   \x1b[2m[{ask_btn}]\x1b[0m"),
                        );
                        hitboxes.push(HitBox {
                            row: cur_y,
                            col_start: left,
                            col_end: left + cw + 1,
                            action: HitAction::AiCustomize,
                        });
                        let ask_col = left + cw + 5;
                        hitboxes.push(HitBox {
                            row: cur_y,
                            col_start: ask_col,
                            col_end: ask_col + aw + 1,
                            action: HitAction::OpenAskAi,
                        });
                    }
                }
            }
        }

        View::PickSubcmd | View::PickTarget => {
            let is_subcmd = matches!(p.view, View::PickSubcmd);
            let title = if is_subcmd {
                format!("What should {} do?", trunc_chars(p.current_cmd, 36))
            } else {
                format!("Pick a {}", trunc_chars(&p.daemon.target_label, 36))
            };
            let right_btn = if is_subcmd { "[ ⚑ All Options ]" } else { "[ ← Back ]" };
            let rbtn_w = right_btn.chars().count() as u16;
            let rbtn_col = left + box_w - rbtn_w;
            push_line(&mut out, ws_top, left, &format!("\x1b[1m{title}\x1b[0m"));
            out.push_str(&format!("\x1b[{ws_top};{rbtn_col}H\x1b[2m{right_btn}\x1b[0m"));
            hitboxes.push(HitBox {
                row: ws_top,
                col_start: rbtn_col,
                col_end: rbtn_col + rbtn_w - 1,
                action: if is_subcmd {
                    HitAction::SkipToHub
                } else {
                    HitAction::Back
                },
            });

            let res = filter_option_items(p.option_items, p.search, p.show_all, true);
            list_row_count = res.indices.len();
            has_show_more = res.has_show_more;

            let search_row = ws_top + 2;
            let badge = if res.has_show_more {
                format!("top {} of {}", res.indices.len(), res.total_matches)
            } else {
                format!("{} shown", res.indices.len())
            };
            draw_search_bar(
                &mut out,
                search_row,
                left,
                box_w,
                p.search,
                if is_subcmd {
                    "Filter actions..."
                } else {
                    "Filter targets..."
                },
                &badge,
            );

            let list_start = search_row + 2;
            max_visible_rows = ws_bot.saturating_sub(list_start) as usize + 1;
            let max_items = max_visible_rows.max(1);
            let vis_slots = if has_show_more && res.indices.len() >= max_items {
                max_items.saturating_sub(1)
            } else {
                max_items
            };
            let start = p.scroll.min(res.indices.len().saturating_sub(vis_slots));
            let end = (start + vis_slots).min(res.indices.len());

            for (offset, &item_idx) in res.indices[start..end].iter().enumerate() {
                let row_idx = start + offset;
                let row_y = list_start + offset as u16;
                if row_y > ws_bot {
                    break;
                }
                let it = &p.option_items[item_idx];
                let selected = p.focus_finish.is_none() && p.cursor == row_idx;
                let line = render_option_row(it, is_subcmd, selected, inner_w + 2);
                push_line(&mut out, row_y, left, &line);
                hitboxes.push(HitBox {
                    row: row_y,
                    col_start: left,
                    col_end: left + box_w - 1,
                    action: HitAction::Row(row_idx),
                });
            }

            if has_show_more {
                let more_y = list_start + (end - start) as u16;
                if more_y <= ws_bot {
                    let selected = p.focus_finish.is_none() && p.cursor == res.indices.len();
                    let label = format!("▾  Show all {} choices", res.total_matches);
                    push_line(
                        &mut out,
                        more_y,
                        left,
                        &render_action_link(&label, selected, inner_w + 2),
                    );
                    hitboxes.push(HitBox {
                        row: more_y,
                        col_start: left,
                        col_end: left + box_w - 1,
                        action: HitAction::ShowAll,
                    });
                }
            }
        }

        View::Hub => {
            let cards = build_hub_cards(p.daemon);
            list_row_count = cards.len();

            push_line(
                &mut out,
                ws_top,
                left,
                "\x1b[1mCustomize more\x1b[0m \x1b[2m(optional — or Run / Edit below)\x1b[0m",
            );

            let card_start = ws_top + 2;
            let compact = ws_bot.saturating_sub(card_start) < (cards.len() as u16 * 2);
            let step = if compact { 1u16 } else { 2u16 };

            for (idx, card) in cards.iter().enumerate() {
                let row_y = card_start + (idx as u16 * step);
                if row_y > ws_bot {
                    break;
                }
                let selected = p.focus_finish.is_none() && p.cursor == idx;
                let prefix = if selected { "\x1b[1;36m▶ " } else { "  " };
                let bg = if selected { "\x1b[100m" } else { "" };
                let icon_col = match idx {
                    0 => "\x1b[1;36m",
                    1 => "\x1b[1;34m",
                    2 => "\x1b[1;37m",
                    _ => "\x1b[1;35m",
                };
                let title_w = 28usize.min(inner_w / 2);
                let desc_w = inner_w.saturating_sub(title_w + 6);
                let title = pad_right(&card.title, title_w);
                let sub = pad_right(&card.subtitle, desc_w);
                let line = format!(
                    "{bg}{prefix}{icon_col}{}  \x1b[0m{bg}\x1b[1m{title}\x1b[0m{bg}  \x1b[2m{sub}\x1b[0m",
                    card.icon
                );
                push_line(&mut out, row_y, left, &line);
                hitboxes.push(HitBox {
                    row: row_y,
                    col_start: left,
                    col_end: left + box_w - 1,
                    action: HitAction::Row(idx),
                });
            }
        }

        View::PickFlags => {
            let chk_cnt = p.flag_sel.checked.len();
            let title = if chk_cnt > 0 {
                format!("Pick options ({chk_cnt} checked)")
            } else {
                "Pick options".to_string()
            };
            let back_lbl = "[ ← Back ]";
            let back_col = left + box_w - back_lbl.chars().count() as u16;
            push_line(&mut out, ws_top, left, &format!("\x1b[1m{title}\x1b[0m"));
            out.push_str(&format!("\x1b[{ws_top};{back_col}H\x1b[2m{back_lbl}\x1b[0m"));
            hitboxes.push(HitBox {
                row: ws_top,
                col_start: back_col,
                col_end: left + box_w - 1,
                action: HitAction::Back,
            });

            let res = filter_option_items(p.option_items, p.search, p.show_all, true);
            list_row_count = res.indices.len();
            has_show_more = res.has_show_more;

            let search_row = ws_top + 2;
            let badge = if res.has_show_more {
                format!("top {} of {}", res.indices.len(), res.total_matches)
            } else {
                format!("{} shown", res.indices.len())
            };
            draw_search_bar(
                &mut out,
                search_row,
                left,
                box_w,
                p.search,
                "Search flags (e.g. \"hidden\", \"size\", \"quiet\")...",
                &badge,
            );

            let list_start = search_row + 2;
            let list_bot = ws_bot.saturating_sub(2);
            max_visible_rows = list_bot.saturating_sub(list_start) as usize + 1;
            let max_items = max_visible_rows.max(1);
            let vis_slots = if has_show_more && res.indices.len() >= max_items {
                max_items.saturating_sub(1)
            } else {
                max_items
            };
            let start = p.scroll.min(res.indices.len().saturating_sub(vis_slots));
            let end = (start + vis_slots).min(res.indices.len());

            for (offset, &item_idx) in res.indices[start..end].iter().enumerate() {
                let row_idx = start + offset;
                let row_y = list_start + offset as u16;
                if row_y > list_bot {
                    break;
                }
                let it = &p.option_items[item_idx];
                let selected = p.focus_finish.is_none() && p.cursor == row_idx;
                let checked = p.flag_sel.checked.contains(&item_idx);
                let line = render_flag_row(it, checked, selected, inner_w + 2);
                push_line(&mut out, row_y, left, &line);
                hitboxes.push(HitBox {
                    row: row_y,
                    col_start: left,
                    col_end: left + box_w - 1,
                    action: HitAction::Row(row_idx),
                });
            }

            if has_show_more {
                let more_y = list_start + (end - start) as u16;
                if more_y <= list_bot {
                    let selected = p.focus_finish.is_none() && p.cursor == res.indices.len();
                    let label = format!("▾  Show all {} options", res.total_matches);
                    push_line(
                        &mut out,
                        more_y,
                        left,
                        &render_action_link(&label, selected, inner_w + 2),
                    );
                    hitboxes.push(HitBox {
                        row: more_y,
                        col_start: left,
                        col_end: left + box_w - 1,
                        action: HitAction::ShowAll,
                    });
                }
            }

            let apply_y = (list_bot + 1).min(ws_bot);
            let apply_btn = if chk_cnt > 0 {
                format!(" ✓ Apply ({chk_cnt}) ")
            } else {
                " ✓ Add Highlighted ".to_string()
            };
            let aw = apply_btn.chars().count() as u16;
            let cancel_btn = " ← Back ";
            let cw = cancel_btn.chars().count() as u16;
            push_line(
                &mut out,
                apply_y,
                left,
                &format!("\x1b[1;30;42m{apply_btn}\x1b[0m  \x1b[2m{cancel_btn}\x1b[0m"),
            );
            hitboxes.push(HitBox {
                row: apply_y,
                col_start: left,
                col_end: left + aw - 1,
                action: HitAction::ApplyFlags,
            });
            hitboxes.push(HitBox {
                row: apply_y,
                col_start: left + aw + 2,
                col_end: left + aw + 2 + cw - 1,
                action: HitAction::Back,
            });
        }

        View::PickValue => {
            let back_lbl = "[ ← Back ]";
            let back_col = left + box_w - back_lbl.chars().count() as u16;
            push_line(
                &mut out,
                ws_top,
                left,
                &format!(
                    "\x1b[1mPick value for \x1b[33m{}\x1b[0m",
                    trunc_chars(&p.daemon.pending_flag, inner_w.saturating_sub(20).max(12))
                ),
            );
            out.push_str(&format!("\x1b[{ws_top};{back_col}H\x1b[2m{back_lbl}\x1b[0m"));
            hitboxes.push(HitBox {
                row: ws_top,
                col_start: back_col,
                col_end: left + box_w - 1,
                action: HitAction::Back,
            });

            list_row_count = p.option_items.len();
            let list_start = ws_top + 2;
            max_visible_rows = ws_bot.saturating_sub(list_start) as usize + 1;
            let start = p.scroll.min(p.option_items.len().saturating_sub(max_visible_rows));
            let end = (start + max_visible_rows).min(p.option_items.len());
            for (offset, it) in p.option_items[start..end].iter().enumerate() {
                let row_idx = start + offset;
                let row_y = list_start + offset as u16;
                let selected = p.focus_finish.is_none() && p.cursor == row_idx;
                let line = render_option_row(it, false, selected, inner_w + 2);
                push_line(&mut out, row_y, left, &line);
                hitboxes.push(HitBox {
                    row: row_y,
                    col_start: left,
                    col_end: left + box_w - 1,
                    action: HitAction::Row(row_idx),
                });
            }
        }

        View::PickArg { redir_op } => {
            let header = if let Some(op) = redir_op {
                let verb = if op == ">>" { "append to" } else { "save into" };
                format!("Pick or type filename to {verb} ({op}):")
            } else if p.daemon.pending_kind == "arg_for_flag" && !p.daemon.pending_flag.is_empty() {
                format!(
                    "Value for \x1b[33m{} {}\x1b[0m",
                    trunc_chars(&p.daemon.pending_flag, 24),
                    trunc_chars(&p.daemon.pending_hint, inner_w.saturating_sub(36).max(12))
                )
            } else {
                "Pick file/folder or type value:".to_string()
            };
            let back_lbl = "[ ← Back ]";
            let back_col = left + box_w - back_lbl.chars().count() as u16;
            push_line(&mut out, ws_top, left, &format!("\x1b[1m{header}\x1b[0m"));
            out.push_str(&format!("\x1b[{ws_top};{back_col}H\x1b[2m{back_lbl}\x1b[0m"));
            hitboxes.push(HitBox {
                row: ws_top,
                col_start: back_col,
                col_end: left + box_w - 1,
                action: HitAction::Back,
            });

            let res = filter_file_entries(p.file_entries, p.search, p.show_all);
            let typed = p.search.trim();
            let has_typed = !typed.is_empty();
            let row_offset = usize::from(has_typed);
            list_row_count = res.indices.len() + row_offset;
            has_show_more = res.has_show_more;

            let search_row = ws_top + 2;
            let badge = if has_typed {
                "Enter uses typed".to_string()
            } else if res.has_show_more {
                format!("top {} of {}", res.indices.len(), res.total_matches)
            } else {
                format!("{} items", res.indices.len())
            };
            draw_search_bar(
                &mut out,
                search_row,
                left,
                box_w,
                p.search,
                "Type value or filter files...",
                &badge,
            );

            let mut list_start = search_row + 2;
            if has_typed && list_start < ws_bot {
                let sel_typed = p.focus_finish.is_none() && p.cursor == 0;
                let ptr = if sel_typed { "\x1b[1;36m▶ " } else { "  " };
                let pill = format!(" ✎ Use typed: \"{}\" ", trunc_chars(typed, 40));
                let pw = pill.chars().count() as u16;
                let pill_style = if sel_typed {
                    "\x1b[1;30;43m"
                } else {
                    "\x1b[33m"
                };
                push_line(
                    &mut out,
                    list_start,
                    left,
                    &format!("{ptr}{pill_style}{pill}\x1b[0m  \x1b[2m(Enter or click)\x1b[0m"),
                );
                hitboxes.push(HitBox {
                    row: list_start,
                    col_start: left,
                    col_end: (left + pw + 2).min(left + box_w - 1),
                    action: HitAction::UseTypedArg,
                });
                list_start += 2;
            }

            max_visible_rows = ws_bot.saturating_sub(list_start) as usize + 1;
            let max_items = max_visible_rows.max(1);
            let vis_slots = if has_show_more && res.indices.len() >= max_items {
                max_items.saturating_sub(1)
            } else {
                max_items
            };
            let start = p.scroll.min(res.indices.len().saturating_sub(vis_slots));
            let end = (start + vis_slots).min(res.indices.len());

            for (offset, &fidx) in res.indices[start..end].iter().enumerate() {
                let row_idx = row_offset + start + offset;
                let row_y = list_start + offset as u16;
                if row_y > ws_bot {
                    break;
                }
                let fe = &p.file_entries[fidx];
                let selected = p.focus_finish.is_none() && p.cursor == row_idx;
                let suffix = if fe.is_dir { "/" } else { "" };
                let label = format!("{}{suffix}", fe.name);
                let ptr = if selected { "\x1b[1;36m▶ " } else { "  " };
                let bg = if selected { "\x1b[100m" } else { "" };
                let col_tag = if fe.is_dir { "\x1b[1;34m" } else { "\x1b[0m" };
                let kind_note = if fe.is_dir { "folder" } else { "file" };
                let body = pad_right(&label, inner_w.saturating_sub(12));
                push_line(
                    &mut out,
                    row_y,
                    left,
                    &format!("{bg}{ptr}{col_tag}{body}\x1b[0m{bg}  \x1b[2m{kind_note:<6}\x1b[0m"),
                );
                hitboxes.push(HitBox {
                    row: row_y,
                    col_start: left,
                    col_end: left + box_w - 1,
                    action: HitAction::Row(row_idx),
                });
            }

            if has_show_more {
                let more_y = list_start + (end - start) as u16;
                if more_y <= ws_bot {
                    let selected = p.focus_finish.is_none() && p.cursor == list_row_count;
                    let label = format!("▾  Show all {} items", res.total_matches);
                    push_line(
                        &mut out,
                        more_y,
                        left,
                        &render_action_link(&label, selected, inner_w + 2),
                    );
                    hitboxes.push(HitBox {
                        row: more_y,
                        col_start: left,
                        col_end: left + box_w - 1,
                        action: HitAction::ShowAll,
                    });
                }
            }
        }

        View::PickChain => {
            let back_lbl = "[ ← Back ]";
            let back_col = left + box_w - back_lbl.chars().count() as u16;
            push_line(&mut out, ws_top, left, "\x1b[1mChain or save output\x1b[0m");
            out.push_str(&format!("\x1b[{ws_top};{back_col}H\x1b[2m{back_lbl}\x1b[0m"));
            hitboxes.push(HitBox {
                row: ws_top,
                col_start: back_col,
                col_end: left + box_w - 1,
                action: HitAction::Back,
            });

            let choices = [
                ("Then run if OK ( && )", "Run next command on success"),
                ("Fallback if fails ( || )", "Run only if first fails"),
                ("Save to file ( > )", "Write output to new file"),
                ("Append to file ( >> )", "Add output onto file"),
            ];
            list_row_count = choices.len();
            let list_start = ws_top + 2;
            for (idx, (title, sub)) in choices.iter().enumerate() {
                let row_y = list_start + (idx as u16 * 2);
                if row_y > ws_bot {
                    break;
                }
                let selected = p.focus_finish.is_none() && p.cursor == idx;
                let ptr = if selected { "\x1b[1;36m▶ " } else { "  " };
                let bg = if selected { "\x1b[100m" } else { "" };
                let tw = 30usize.min(inner_w / 2);
                let sw = inner_w.saturating_sub(tw + 4);
                push_line(
                    &mut out,
                    row_y,
                    left,
                    &format!(
                        "{bg}{ptr}\x1b[1;32m{}\x1b[0m{bg}  \x1b[2m{}\x1b[0m",
                        pad_right(title, tw),
                        pad_right(sub, sw)
                    ),
                );
                hitboxes.push(HitBox {
                    row: row_y,
                    col_start: left,
                    col_end: left + box_w - 1,
                    action: HitAction::Row(idx),
                });
            }
        }
    }

    // Pinned Finish Bar (only when a real command is built)
    if has_real_cmd {
        let fin_row = rows.saturating_sub(2);
        let sep_row = fin_row.saturating_sub(1);
        out.push_str(&format!("\x1b[{sep_row};{left}H\x1b[2m"));
        for _ in 0..box_w {
            out.push('─');
        }
        out.push_str("\x1b[0m\x1b[K");

        let run_txt = if p.confirming_run {
            " ⚠ Confirm Run! Ctrl+R "
        } else {
            " ▶  Run Now   Ctrl+R "
        };
        let edit_txt = " ✎  Put on Prompt   Ctrl+E ";
        let rw = run_txt.chars().count() as u16;
        let ew = edit_txt.chars().count() as u16;

        let run_style = if p.confirming_run {
            "\x1b[1;37;41m"
        } else if p.focus_finish == Some(FinishBtn::Run) {
            "\x1b[1;30;42m"
        } else {
            "\x1b[1;32;40m"
        };
        let edit_style = if p.confirming_run || p.focus_finish == Some(FinishBtn::Edit) {
            "\x1b[1;30;46m"
        } else {
            "\x1b[1;36;40m"
        };

        out.push_str(&format!("\x1b[{fin_row};{left}H\x1b[K"));
        out.push_str(&format!(
            "{run_style}[{run_txt}]\x1b[0m   {edit_style}[{edit_txt}]\x1b[0m"
        ));
        let run_end = left + rw + 1;
        hitboxes.push(HitBox {
            row: fin_row,
            col_start: left,
            col_end: run_end,
            action: HitAction::RunNow,
        });
        let edit_start = run_end + 4;
        hitboxes.push(HitBox {
            row: fin_row,
            col_start: edit_start,
            col_end: edit_start + ew + 1,
            action: HitAction::PutOnPrompt,
        });
    }

    let hint = if p.confirming_run {
        "⚠ Confirm dangerous/AI command: press Ctrl+R (or click) again to RUN, or Ctrl+E to Put on Prompt"
    } else {
        match p.view {
            View::PickCmd { .. } => {
                "↑/↓ or Click · Type goal or cmd · Tab switch · Ctrl+A Ask AI · Esc cancel"
            }
            View::Walkthrough { .. } => {
                "↑/↓ or Click answer · Type custom value · Enter next · Ctrl+A AI · Esc back"
            }
            View::AskAi => {
                "Type plain English & press Enter · Ctrl+R run · Ctrl+E put on prompt · Esc back"
            }
            View::PickFlags => {
                "↑/↓ move · Tab/Click check · Type to filter · Enter apply · Esc back"
            }
            View::Hub => "↑/↓ or Click · Ctrl+A AI · Ctrl+Z undo · Ctrl+R run · Ctrl+E edit",
            _ => "↑/↓ or Click · Enter select · Ctrl+R run · Ctrl+E edit · Esc back",
        }
    };
    push_line(
        &mut out,
        rows,
        left,
        &format!("\x1b[2m{}\x1b[0m", trunc_chars(hint, box_w as usize)),
    );

    RenderedFrame {
        ansi: out,
        hitboxes,
        list_row_count,
        has_show_more,
        max_visible_rows,
    }
}

fn draw_search_bar(
    out: &mut String,
    row: u16,
    left: u16,
    box_w: u16,
    search: &str,
    placeholder: &str,
    badge: &str,
) {
    let clean_badge = clean_text(badge);
    let badge_w = clean_badge.chars().count();
    let avail = (box_w as usize).saturating_sub(badge_w + 7).max(16);
    let body = if search.is_empty() {
        format!("\x1b[2m{}\x1b[0m", trunc_chars(placeholder, avail))
    } else {
        format!(
            "\x1b[1;37m{}\x1b[0m\x1b[5m_\x1b[0m",
            trunc_chars(search, avail.saturating_sub(1))
        )
    };
    let badge_col = left + box_w.saturating_sub(badge_w as u16);
    push_line(out, row, left, &format!("\x1b[1;36m>\x1b[0m  {body}"));
    out.push_str(&format!("\x1b[{row};{badge_col}H\x1b[2m{clean_badge}\x1b[0m"));
}

fn render_walkthrough_row(
    wt: &crate::tui::walkthroughs::Walkthrough,
    selected: bool,
    width: usize,
) -> String {
    let ptr = if selected { "\x1b[1;36m▶ " } else { "  " };
    let bg = if selected { "\x1b[100m" } else { "" };
    let badge = format!("[guided: {}]", clean_text(wt.preview_cmd));
    let bw = 20usize.min(width / 3);
    let tw = width.saturating_sub(bw + 7);
    format!(
        "{bg}{ptr}\x1b[1;32m✦  {}\x1b[0m{bg}  \x1b[2m{}\x1b[0m",
        pad_right(wt.title, tw),
        pad_right(&badge, bw)
    )
}

fn render_ai_row(query: &str, selected: bool, width: usize) -> String {
    let ptr = if selected { "\x1b[1;36m▶ " } else { "  " };
    let bg = if selected { "\x1b[100m" } else { "" };
    let q_trunc = trunc_chars(query, width.saturating_sub(32).max(12));
    let label = format!("Ask AI: \"{q_trunc}\"");
    let bw = 18usize;
    let lw = width.saturating_sub(bw + 6);
    format!(
        "{bg}{ptr}\x1b[1;33m✦  {}\x1b[0m{bg}  \x1b[2m{}\x1b[0m",
        pad_right(&label, lw),
        pad_right("[Ask AI · Ctrl+A]", bw)
    )
}

fn render_ai_example_row(example: &str, selected: bool, width: usize) -> String {
    let ptr = if selected { "\x1b[1;36m▶ " } else { "  " };
    let bg = if selected { "\x1b[100m" } else { "" };
    let tw = width.saturating_sub(18).max(20);
    format!(
        "{bg}{ptr}\x1b[1;32m✦  \"{}\"\x1b[0m{bg}  \x1b[2m[click to ask]\x1b[0m",
        pad_right(example, tw)
    )
}

fn render_menu_row(entry: &MenuEntry, recipes_first: bool, selected: bool, width: usize) -> String {
    let ptr = if selected { "\x1b[1;36m▶ " } else { "  " };
    let bg = if selected { "\x1b[100m" } else { "" };
    let short_desc = simplify_desc(&entry.desc, 48);

    if recipes_first {
        let cmd_w = 26usize.min(width / 3);
        let desc_w = width.saturating_sub(cmd_w + 6);
        let goal = pad_right(&short_desc, desc_w);
        let cmd = pad_right(&entry.insert, cmd_w);
        return format!(
            "{bg}{ptr}\x1b[1;37m{goal}\x1b[0m{bg}  \x1b[1;32m{cmd}\x1b[0m"
        );
    }

    let name_w = 18usize.min(width / 3);
    let cat_w = 11usize;
    let desc_w = width.saturating_sub(name_w + cat_w + 8);
    let name = pad_right(&entry.insert, name_w);
    let cat_tag = if entry.is_recipe {
        pad_right("[Recipe]", cat_w)
    } else {
        pad_right(&format!("[{}]", entry.category), cat_w)
    };
    let cat_col = if entry.is_recipe {
        "\x1b[1;32m"
    } else {
        "\x1b[36m"
    };
    let desc = pad_right(&short_desc, desc_w);
    format!(
        "{bg}{ptr}\x1b[1;37m{name}\x1b[0m{bg} {cat_col}{cat_tag}\x1b[0m{bg} \x1b[2m{desc}\x1b[0m"
    )
}

fn render_option_row(it: &OptionItem, is_subcmd: bool, selected: bool, width: usize) -> String {
    let ptr = if selected { "\x1b[1;36m▶ " } else { "  " };
    let bg = if selected { "\x1b[100m" } else { "" };
    let lbl_w = 22usize.min(width / 3);
    let desc_w = width.saturating_sub(lbl_w + 5);
    let col = if is_subcmd { "\x1b[1;35m" } else { "\x1b[1;32m" };
    let short_desc = simplify_desc(&it.desc, 48);
    format!(
        "{bg}{ptr}{col}{}\x1b[0m{bg} \x1b[2m{}\x1b[0m",
        pad_right(&it.label, lbl_w),
        pad_right(&short_desc, desc_w)
    )
}

fn render_flag_row(it: &OptionItem, checked: bool, selected: bool, width: usize) -> String {
    let ptr = if selected { "\x1b[1;36m▶" } else { " " };
    let bg = if selected { "\x1b[100m" } else { "" };
    let box_str = if checked {
        "\x1b[1;32m[✓]\x1b[0m"
    } else {
        "\x1b[2m[ ]\x1b[0m"
    };
    let lbl_w = 24usize.min(width / 3);
    let badge = if it.takes_value { "[+val] " } else { "" };
    let desc_w = width.saturating_sub(lbl_w + badge.len() + 9);
    let short_desc = simplify_desc(&it.desc, 46);
    format!(
        "{bg}{ptr} {box_str}{bg} \x1b[1;36m{}\x1b[0m{bg} \x1b[33m{badge}\x1b[0m{bg}\x1b[2m{}\x1b[0m",
        pad_right(&it.label, lbl_w),
        pad_right(&short_desc, desc_w)
    )
}

fn render_action_link(label: &str, selected: bool, width: usize) -> String {
    let ptr = if selected { "\x1b[1;36m▶ " } else { "  " };
    let bg = if selected { "\x1b[100m" } else { "" };
    format!(
        "{bg}{ptr}\x1b[36m{}\x1b[0m",
        pad_right(label, width.saturating_sub(3))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::ai::AiResult;

    #[test]
    fn test_render_sanitizes_ansi_osc_and_bidi_from_untrusted_fields() {
        let daemon = DaemonState {
            target_label: "servers\x1b]2;pwn\x07".to_string(),
            pending_flag: "--fmt\x1b[31m".to_string(),
            pending_hint: "<val>\x1b]52;c;AAAA\x07".to_string(),
            explain: "Expl\x1b[31main\u{202E}".to_string(),
            safety: "CAUTION:\r\x1b[2Jwipe".to_string(),
            ..Default::default()
        };

        let ai_res = AiStatus::Ready(AiResult {
            cmd: "ls \x1b[31m-la\x1b[0m".to_string(),
            summary: "List\x1b]0;title\x07 files".to_string(),
            steps: vec![("-la\x1b[31m".into(), "all\x1b[0m".into())],
            model: "Ollama · m\x1b]2;evil\x07".to_string(),
        });

        let flag_sel = FlagSelection::default();
        let params = RenderParams {
            cols: 110,
            rows: 34,
            view: &View::AskAi,
            current_cmd: "ls \x1b[31m-la\x1b[0m",
            can_undo: false,
            confirming_run: true,
            daemon: &daemon,
            tab_idx: 0,
            search: "list\x1b[31m",
            show_all: false,
            cursor: 0,
            scroll: 0,
            focus_finish: None,
            menu_entries: &[],
            option_items: &[],
            file_entries: &[],
            flag_sel: &flag_sel,
            cwd: "/tmp/\x1b]2;evil\x07dir",
            ai_status: &ai_res,
            ai_badge: "Ollama · bad\x1b[31m",
        };

        let frame = render_frame(&params);
        assert!(!frame.ansi.contains("pwn"));
        assert!(!frame.ansi.contains("title\x07"));
        assert!(!frame.ansi.contains("evil"));
        assert!(!frame.ansi.contains("AAAA"));
        assert!(!frame.ansi.contains('\u{202E}'));
        assert!(!frame.ansi.contains('\r'));
        assert!(!frame.ansi.contains("\x1b[2J"));
        assert!(!frame.ansi.contains("bad[31m"));
        assert!(!frame.ansi.contains("list[31m"));
        assert!(frame.ansi.contains("List files"));
        assert!(frame.ansi.contains("Confirm Run!"));

        let hub_frame = render_frame(&RenderParams {
            view: &View::Hub,
            ..params
        });
        assert!(!hub_frame.ansi.contains("Expl[31main"));
        assert!(!hub_frame.ansi.contains('\u{202E}'));
        assert!(!hub_frame.ansi.contains("\x1b[2J"));
        assert!(hub_frame.ansi.contains("Explain"));
        assert!(hub_frame.ansi.contains("CAUTION: wipe"));

        let tgt_frame = render_frame(&RenderParams {
            view: &View::PickTarget,
            ..params
        });
        assert!(!tgt_frame.ansi.contains("pwn"));
        assert!(tgt_frame.ansi.contains("Pick a servers"));

        let mut arg_daemon = daemon.clone();
        arg_daemon.pending_kind = "arg_for_flag".to_string();
        let arg_frame = render_frame(&RenderParams {
            view: &View::PickArg { redir_op: None },
            daemon: &arg_daemon,
            ..params
        });
        assert!(!arg_frame.ansi.contains("AAAA"));
        assert!(!arg_frame.ansi.contains("[31m\x1b"));
        assert!(arg_frame.ansi.contains("--fmt"));
    }
}
