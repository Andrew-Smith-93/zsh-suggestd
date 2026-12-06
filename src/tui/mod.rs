pub mod ai;
pub mod render;
pub mod state;
pub mod tty;
pub mod walkthroughs;

use std::panic;
use std::sync::mpsc;

use crate::categories::safety_warning;
use crate::engine::SuggestEngine;
use crate::model::sanitize_command_line;
use crate::server;

use ai::{detect_provider, spawn_ai_request_for_shell, AiProvider, AiResult, AiStatus};
use render::{render_frame, RenderOptions, RenderParams, RenderedFrame};
use state::{
    build_hub_cards, filter_file_entries, filter_option_items, filter_pick_rows, list_dir_files,
    parse_items_tsv, parse_menu_tsv, parse_state_tsv, shell_quote_arg, tabs_for_mode, CmdMode,
    DaemonState, FileEntry, FinishBtn, FlagSelection, HitAction, HitBox, HubCardKind, MenuEntry,
    OptionItem, PickRow, View, AI_EXAMPLES,
};
use tty::{InputEvent, Tty};
use walkthroughs::{StepKind, WALKTHROUGHS};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TuiOutcome {
    Run(String),
    Edit(String),
    Cancelled,
}

pub trait TuiBackend {
    fn raw_menu(&mut self, pipe_only: bool) -> String;
    fn raw_items(&mut self, cwd: &str, buf: &str, want_kind: &str) -> String;
    fn raw_state(&mut self, cwd: &str, buf: &str) -> String;
}

pub struct LiveBackend {
    fallback: Option<SuggestEngine>,
}

impl LiveBackend {
    pub fn new() -> Self {
        Self { fallback: None }
    }

    fn engine(&mut self) -> &SuggestEngine {
        self.fallback.get_or_insert_with(SuggestEngine::new)
    }
}

impl TuiBackend for LiveBackend {
    fn raw_menu(&mut self, pipe_only: bool) -> String {
        let mode = if pipe_only { "pipe" } else { "all" };
        if let Some(resp) = server::query_socket(&format!("RAW_MENU\t{mode}\n")) {
            return resp;
        }
        self.engine().raw_menu_tsv(pipe_only)
    }

    fn raw_items(&mut self, cwd: &str, buf: &str, want_kind: &str) -> String {
        let req = format!(
            "RAW_ITEMS\t{}\t{}\t{}\n",
            cwd.replace(['\t', '\n', '\r'], " "),
            want_kind.replace(['\t', '\n', '\r'], " "),
            buf.replace(['\t', '\n', '\r'], " "),
        );
        if let Some(resp) = server::query_socket(&req) {
            return resp;
        }
        self.engine().raw_items_tsv(cwd, buf, want_kind)
    }

    fn raw_state(&mut self, cwd: &str, buf: &str) -> String {
        let req = format!(
            "RAW_STATE\t{}\t{}\n",
            cwd.replace(['\t', '\n', '\r'], " "),
            buf.replace(['\t', '\n', '\r'], " "),
        );
        if let Some(resp) = server::query_socket(&req) {
            return resp;
        }
        self.engine().raw_state_tsv(cwd, buf)
    }
}

pub struct App<B: TuiBackend> {
    pub backend: B,
    pub cwd: String,
    pub view: View,
    pub stack: Vec<String>,
    pub daemon: DaemonState,
    pub tab_idx: usize,
    pub search: String,
    pub show_all: bool,
    pub cursor: usize,
    pub scroll: usize,
    pub focus_finish: Option<FinishBtn>,
    pub menu_all: Option<Vec<MenuEntry>>,
    pub menu_pipe: Option<Vec<MenuEntry>>,
    pub option_items: Vec<OptionItem>,
    pub file_entries: Vec<FileEntry>,
    pub flag_sel: FlagSelection,
    pub ai_provider: Option<AiProvider>,
    pub ai_badge: String,
    pub ai_status: AiStatus,
    ai_rx: Option<mpsc::Receiver<Result<AiResult, String>>>,
    ai_origin_depth: Option<usize>,
    pub confirm_dangerous_run: Option<String>,
    pub outcome: Option<TuiOutcome>,
    pub render_opts: RenderOptions,
    pub shell_name: String,
    last_hitboxes: Vec<HitBox>,
    last_row_count: usize,
    last_has_more: bool,
    last_max_vis: usize,
}

impl<B: TuiBackend> App<B> {
    #[allow(dead_code)]
    pub fn new(cwd: &str, initial_buf: &str, backend: B) -> Self {
        Self::new_with_opts(cwd, initial_buf, backend, "zsh", RenderOptions::default())
    }

    pub fn new_with_opts(
        cwd: &str,
        initial_buf: &str,
        backend: B,
        shell_name: &str,
        render_opts: RenderOptions,
    ) -> Self {
        let mut app = Self {
            backend,
            cwd: cwd.to_string(),
            view: View::PickCmd { mode: CmdMode::Root },
            stack: Vec::new(),
            daemon: DaemonState::default(),
            tab_idx: 0,
            search: String::new(),
            show_all: false,
            cursor: 0,
            scroll: 0,
            focus_finish: None,
            menu_all: None,
            menu_pipe: None,
            option_items: Vec::new(),
            file_entries: list_dir_files(cwd, &[]),
            flag_sel: FlagSelection::default(),
            ai_provider: None,
            ai_badge: "Auto-detect".to_string(),
            ai_status: AiStatus::Idle,
            ai_rx: None,
            ai_origin_depth: None,
            confirm_dangerous_run: None,
            outcome: None,
            render_opts,
            shell_name: shell_name.to_string(),
            last_hitboxes: Vec::new(),
            last_row_count: 0,
            last_has_more: false,
            last_max_vis: 6,
        };

        app.apply_initial_buffer(initial_buf);
        app
    }

    fn apply_initial_buffer(&mut self, initial_buf: &str) {
        let trimmed = initial_buf.trim();
        if trimmed.is_empty() {
            self.ensure_menu_loaded(false);
            return;
        }
        if let Some(left) = trimmed.strip_suffix("||").map(|s| s.trim()) {
            if !left.is_empty() {
                self.stack.push(left.to_string());
                self.open_cmd_view(CmdMode::Or);
                return;
            }
        }
        if let Some(left) = trimmed.strip_suffix("&&").map(|s| s.trim()) {
            if !left.is_empty() {
                self.stack.push(left.to_string());
                self.open_cmd_view(CmdMode::And);
                return;
            }
        }
        if let Some(left) = trimmed.strip_suffix('|').map(|s| s.trim()) {
            if !left.is_empty() {
                self.stack.push(left.to_string());
                self.open_cmd_view(CmdMode::Pipe);
                return;
            }
        }

        let has_ws = initial_buf.chars().any(|c| c.is_whitespace());
        if !has_ws && trimmed != "sudo" {
            self.ensure_menu_loaded(false);
            self.search = trimmed.to_string();
            return;
        }

        self.push_command(trimmed.to_string(), true);
    }

    pub fn current_cmd(&self) -> &str {
        self.stack.last().map(|s| s.as_str()).unwrap_or("")
    }

    fn ensure_menu_loaded(&mut self, pipe_only: bool) {
        if pipe_only {
            if self.menu_pipe.is_none() {
                let raw = self.backend.raw_menu(true);
                self.menu_pipe = Some(parse_menu_tsv(&raw));
            }
        } else if self.menu_all.is_none() {
            let raw = self.backend.raw_menu(false);
            self.menu_all = Some(parse_menu_tsv(&raw));
        }
    }

    fn active_menu(&self) -> &[MenuEntry] {
        let pipe = matches!(self.view, View::PickCmd { mode: CmdMode::Pipe });
        if pipe {
            self.menu_pipe.as_deref().unwrap_or(&[])
        } else {
            self.menu_all.as_deref().unwrap_or(&[])
        }
    }

    fn reset_list_nav(&mut self) {
        self.search.clear();
        self.show_all = false;
        self.cursor = 0;
        self.scroll = 0;
        self.focus_finish = None;
        self.flag_sel.checked.clear();
    }

    fn open_cmd_view(&mut self, mode: CmdMode) {
        let pipe = matches!(mode, CmdMode::Pipe);
        self.ensure_menu_loaded(pipe);
        if !self.current_cmd().is_empty() && !matches!(mode, CmdMode::Root) {
            let cur = self.current_cmd().to_string();
            let st_raw = self.backend.raw_state(&self.cwd, &cur);
            self.daemon = parse_state_tsv(&st_raw);
        }
        self.tab_idx = 0;
        self.reset_list_nav();
        self.view = View::PickCmd { mode };
    }

    fn open_items_view(&mut self, kind: &str, view: View) {
        let cur = self.current_cmd().to_string();
        let raw = self.backend.raw_items(&self.cwd, &cur, kind);
        self.option_items = parse_items_tsv(&raw);
        self.reset_list_nav();
        self.view = view;
    }

    fn refresh_daemon_state(&mut self, cmd: &str) {
        let st_raw = self.backend.raw_state(&self.cwd, cmd);
        self.daemon = parse_state_tsv(&st_raw);
        if self.daemon.safety.is_empty() {
            if let Some(w) = safety_warning(cmd) {
                self.daemon.safety = w.to_string();
            }
        }
    }

    pub fn is_ai_origin(&self) -> bool {
        self.ai_origin_depth
            .map(|d| self.stack.len() > d)
            .unwrap_or(false)
    }

    pub fn is_confirming_run(&self) -> bool {
        let cur = self.current_cmd().trim();
        !cur.is_empty() && self.confirm_dangerous_run.as_deref() == Some(cur)
    }

    fn needs_run_confirmation(&self, cmd: &str) -> bool {
        let warn = if !self.daemon.safety.is_empty() {
            self.daemon.safety.as_str()
        } else {
            safety_warning(cmd).unwrap_or("")
        };
        !warn.is_empty() && (self.is_ai_origin() || warn.starts_with("CAUTION:"))
    }

    fn try_run_current(&mut self) {
        let cur = self.current_cmd().trim().to_string();
        if cur.is_empty() {
            return;
        }
        if self.needs_run_confirmation(&cur) {
            if self.confirm_dangerous_run.as_deref() == Some(cur.as_str()) {
                self.confirm_dangerous_run = None;
                self.outcome = Some(TuiOutcome::Run(cur));
            } else {
                self.confirm_dangerous_run = Some(cur);
            }
        } else {
            self.confirm_dangerous_run = None;
            self.outcome = Some(TuiOutcome::Run(cur));
        }
    }

    pub fn push_command(&mut self, next_cmd: String, auto_step: bool) {
        let trimmed = next_cmd.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        self.confirm_dangerous_run = None;
        if self.stack.last().map(|s| s.as_str()) != Some(&trimmed) {
            self.stack.push(trimmed.clone());
        }
        self.refresh_daemon_state(&trimmed);

        if auto_step {
            if self.daemon.is_wrapper {
                self.open_cmd_view(CmdMode::SudoWrap);
                return;
            }
            if self.daemon.pending_kind == "value" {
                self.open_items_view("value", View::PickValue);
                return;
            }
            if self.daemon.pending_kind == "arg_for_flag" {
                self.open_arg_view(None);
                return;
            }
            if !self.daemon.has_args && self.daemon.subcmd_count > 0 {
                self.open_items_view("subcmd", View::PickSubcmd);
                return;
            }
        }
        self.enter_hub();
    }

    fn enter_hub(&mut self) {
        self.option_items.clear();
        self.reset_list_nav();
        self.view = View::Hub;
    }

    fn open_arg_view(&mut self, redir_op: Option<String>) {
        self.file_entries = list_dir_files(&self.cwd, &[]);
        self.reset_list_nav();
        self.view = View::PickArg { redir_op };
    }

    pub fn start_walkthrough(&mut self, wt_idx: usize) {
        self.enter_walkthrough_step(wt_idx, 0, Vec::new());
    }

    fn enter_walkthrough_step(&mut self, wt_idx: usize, mut step_idx: usize, mut answers: Vec<String>) {
        let wt = &WALKTHROUGHS[wt_idx];
        while step_idx < wt.steps.len() {
            if let Some(skip) = wt.steps[step_idx].skip_if {
                if skip(&answers) {
                    answers.push(String::new());
                    step_idx += 1;
                    continue;
                }
            }
            break;
        }

        if step_idx >= wt.steps.len() {
            let built = (wt.build)(&answers);
            self.push_command(built, false);
            return;
        }

        self.reset_list_nav();
        match wt.steps[step_idx].kind {
            StepKind::LocalFiles { exts } => {
                self.file_entries = list_dir_files(&self.cwd, exts);
            }
            StepKind::DaemonTargets { cmd, subcmd } => {
                let query = if subcmd.is_empty() {
                    cmd.to_string()
                } else {
                    format!("{cmd} {subcmd}")
                };
                let raw = self.backend.raw_items(&self.cwd, &query, "target");
                self.option_items = parse_items_tsv(&raw);
            }
            _ => {}
        }
        self.view = View::Walkthrough {
            wt_idx,
            step_idx,
            answers,
        };
    }

    pub fn open_ask_ai(&mut self, initial_prompt: Option<String>) {
        self.ai_rx = None;
        let prov = self
            .ai_provider
            .get_or_insert_with(detect_provider)
            .clone();
        self.ai_badge = prov.badge();
        if matches!(prov, AiProvider::Unconfigured) {
            self.ai_status = AiStatus::Unconfigured;
            self.reset_list_nav();
            self.view = View::AskAi;
            return;
        }
        self.ai_status = AiStatus::Idle;
        self.reset_list_nav();
        self.view = View::AskAi;
        if let Some(q) = initial_prompt {
            let t = q.trim().to_string();
            if !t.is_empty() {
                self.search = t;
                self.submit_ai_prompt();
            }
        }
    }

    fn submit_ai_prompt(&mut self) {
        let prompt = self.search.trim().to_string();
        if prompt.is_empty() {
            return;
        }
        let prov = self
            .ai_provider
            .get_or_insert_with(detect_provider)
            .clone();
        self.ai_badge = prov.badge();
        if matches!(prov, AiProvider::Unconfigured) {
            self.ai_status = AiStatus::Unconfigured;
            return;
        }
        let (label, rx) = spawn_ai_request_for_shell(
            prov,
            prompt.clone(),
            self.cwd.clone(),
            self.shell_name.clone(),
        );
        self.ai_status = AiStatus::Loading {
            prompt,
            label,
            tick: 0,
        };
        self.ai_rx = Some(rx);
    }

    pub fn poll_ai(&mut self) {
        if let AiStatus::Loading { tick, .. } = &mut self.ai_status {
            *tick = tick.wrapping_add(1);
        }
        let Some(rx) = &self.ai_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(mut res)) => {
                self.ai_rx = None;
                self.confirm_dangerous_run = None;
                let cmd = sanitize_command_line(&res.cmd);
                res.cmd = cmd.clone();
                if self.stack.last().map(|s| s.as_str()) != Some(cmd.as_str()) {
                    self.stack.push(cmd.clone());
                }
                self.ai_origin_depth = Some(self.stack.len().saturating_sub(1));
                self.refresh_daemon_state(&cmd);
                self.ai_status = AiStatus::Ready(res);
            }
            Ok(Err(err)) => {
                self.ai_rx = None;
                self.ai_status = AiStatus::Error(err);
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.ai_rx = None;
                self.ai_status = AiStatus::Error("AI worker stopped unexpectedly.".to_string());
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    pub fn undo(&mut self) {
        self.confirm_dangerous_run = None;
        if self.stack.len() > 1 {
            self.stack.pop();
            if self
                .ai_origin_depth
                .map(|d| self.stack.len() <= d)
                .unwrap_or(false)
            {
                self.ai_origin_depth = None;
            }
            let cur = self.current_cmd().to_string();
            self.refresh_daemon_state(&cur);
            if self.daemon.is_wrapper {
                self.open_cmd_view(CmdMode::SudoWrap);
            } else {
                self.enter_hub();
            }
        } else {
            self.clear_all();
        }
    }

    pub fn clear_all(&mut self) {
        self.stack.clear();
        self.daemon = DaemonState::default();
        self.option_items.clear();
        self.ai_rx = None;
        self.ai_origin_depth = None;
        self.confirm_dangerous_run = None;
        self.ai_status = AiStatus::Idle;
        self.open_cmd_view(CmdMode::Root);
    }

    pub fn render(&mut self, cols: u16, rows: u16) -> String {
        let menu_entries: Vec<MenuEntry> = match self.view {
            View::PickCmd { .. } => self.active_menu().to_vec(),
            _ => Vec::new(),
        };
        let params = RenderParams {
            cols,
            rows,
            view: &self.view,
            current_cmd: self.current_cmd(),
            can_undo: self.stack.len() > 1,
            confirming_run: self.is_confirming_run(),
            daemon: &self.daemon,
            tab_idx: self.tab_idx,
            search: &self.search,
            show_all: self.show_all,
            cursor: self.cursor,
            scroll: self.scroll,
            focus_finish: self.focus_finish,
            menu_entries: &menu_entries,
            option_items: &self.option_items,
            file_entries: &self.file_entries,
            flag_sel: &self.flag_sel,
            cwd: &self.cwd,
            ai_status: &self.ai_status,
            ai_badge: &self.ai_badge,
            opts: self.render_opts,
        };
        let RenderedFrame {
            ansi,
            hitboxes,
            list_row_count,
            has_show_more,
            max_visible_rows,
        } = render_frame(&params);

        self.last_hitboxes = hitboxes;
        self.last_row_count = list_row_count;
        self.last_has_more = has_show_more;
        self.last_max_vis = max_visible_rows.max(1);
        ansi
    }

    fn total_selectable_rows(&self) -> usize {
        self.last_row_count + if self.last_has_more { 1 } else { 0 }
    }

    fn sync_scroll(&mut self) {
        let vis = if self.last_has_more && self.last_row_count >= self.last_max_vis {
            self.last_max_vis.saturating_sub(1).max(1)
        } else {
            self.last_max_vis.max(1)
        };
        if self.cursor < self.scroll {
            self.scroll = self.cursor;
        } else if self.cursor < self.last_row_count && self.cursor >= self.scroll + vis {
            self.scroll = self.cursor + 1 - vis;
        }
    }

    pub fn handle_event(&mut self, ev: InputEvent) {
        if !matches!(
            ev,
            InputEvent::CtrlR | InputEvent::MouseClick { .. } | InputEvent::Enter
        ) {
            self.confirm_dangerous_run = None;
        }
        match ev {
            InputEvent::CtrlC => {
                self.outcome = Some(TuiOutcome::Cancelled);
            }
            InputEvent::CtrlA => {
                let seed = match &self.view {
                    View::PickCmd { .. } if !self.search.trim().is_empty() => {
                        Some(self.search.clone())
                    }
                    _ => None,
                };
                self.open_ask_ai(seed);
            }
            InputEvent::CtrlR => {
                self.try_run_current();
            }
            InputEvent::CtrlE => {
                let cur = self.current_cmd().trim().to_string();
                if !cur.is_empty() {
                    self.outcome = Some(TuiOutcome::Edit(cur));
                }
            }
            InputEvent::CtrlZ => {
                if !self.current_cmd().is_empty() {
                    self.undo();
                }
            }
            InputEvent::Esc => self.handle_esc(),
            InputEvent::MouseClick { col, row } => self.handle_click(col, row),
            InputEvent::ScrollUp | InputEvent::PageUp => {
                self.move_cursor(-4, false);
            }
            InputEvent::ScrollDown | InputEvent::PageDown => {
                self.move_cursor(4, false);
            }
            InputEvent::Up => self.move_cursor(-1, true),
            InputEvent::Down => self.move_cursor(1, true),
            InputEvent::Left => self.handle_left_right(-1),
            InputEvent::Right => self.handle_left_right(1),
            InputEvent::Tab => self.handle_tab(false),
            InputEvent::ShiftTab => self.handle_tab(true),
            InputEvent::Backspace => {
                if self.is_searchable_view() && !self.search.is_empty() {
                    self.search.pop();
                    self.cursor = 0;
                    self.scroll = 0;
                    if matches!(self.view, View::AskAi)
                        && !matches!(self.ai_status, AiStatus::Unconfigured)
                    {
                        self.ai_status = AiStatus::Idle;
                        self.ai_rx = None;
                    }
                }
            }
            InputEvent::CtrlU => {
                if self.is_searchable_view() && !self.search.is_empty() {
                    self.search.clear();
                    self.cursor = 0;
                    self.scroll = 0;
                    if matches!(self.view, View::AskAi)
                        && !matches!(self.ai_status, AiStatus::Unconfigured)
                    {
                        self.ai_status = AiStatus::Idle;
                        self.ai_rx = None;
                    }
                }
            }
            InputEvent::CtrlW => {
                if self.is_searchable_view() && !self.search.is_empty() {
                    let trimmed = self.search.trim_end();
                    if let Some(sp) = trimmed.rfind(char::is_whitespace) {
                        self.search.truncate(sp + 1);
                    } else {
                        self.search.clear();
                    }
                    self.cursor = 0;
                    self.scroll = 0;
                }
            }
            InputEvent::Enter => self.activate_focused(),
            InputEvent::Resize => {}
            InputEvent::Char(ch) if self.is_searchable_view() => {
                self.focus_finish = None;
                self.search.push(ch);
                self.cursor = 0;
                self.scroll = 0;
                if matches!(self.view, View::AskAi)
                    && !matches!(
                        self.ai_status,
                        AiStatus::Loading { .. } | AiStatus::Unconfigured
                    )
                {
                    self.ai_status = AiStatus::Idle;
                }
            }
            _ => {}
        }
    }

    fn is_searchable_view(&self) -> bool {
        matches!(
            self.view,
            View::PickCmd { .. }
                | View::PickSubcmd
                | View::PickFlags
                | View::PickTarget
                | View::PickArg { .. }
                | View::Walkthrough { .. }
                | View::AskAi
        )
    }

    fn allows_finish_arrow_step(&self) -> bool {
        !self.current_cmd().is_empty()
            && matches!(
                self.view,
                View::Hub | View::PickValue | View::PickChain | View::PickSubcmd | View::AskAi
            )
    }

    fn move_cursor(&mut self, delta: isize, wrap_to_finish: bool) {
        let total = self.total_selectable_rows();
        if self.focus_finish.is_some() {
            if delta < 0 && total > 0 {
                self.focus_finish = None;
                self.cursor = total - 1;
                self.sync_scroll();
            }
            return;
        }
        if total == 0 {
            if wrap_to_finish && delta > 0 && self.allows_finish_arrow_step() {
                self.focus_finish = Some(FinishBtn::Run);
            }
            return;
        }

        let next = self.cursor as isize + delta;
        if next < 0 {
            self.cursor = 0;
        } else if next as usize >= total {
            if wrap_to_finish && delta == 1 && self.allows_finish_arrow_step() {
                self.focus_finish = Some(FinishBtn::Run);
            } else {
                self.cursor = total - 1;
            }
        } else {
            self.cursor = next as usize;
        }
        self.sync_scroll();
    }

    fn handle_left_right(&mut self, dir: isize) {
        if let Some(btn) = self.focus_finish {
            self.focus_finish = Some(match (btn, dir < 0) {
                (FinishBtn::Edit, true) => FinishBtn::Run,
                (FinishBtn::Run, false) => FinishBtn::Edit,
                (b, _) => b,
            });
            return;
        }
        if matches!(self.view, View::PickCmd { .. }) && self.search.is_empty() {
            self.switch_tab(dir);
        }
    }

    fn handle_tab(&mut self, backwards: bool) {
        match self.view {
            View::PickCmd { .. } => {
                self.search.clear();
                self.switch_tab(if backwards { -1 } else { 1 });
            }
            View::PickFlags => {
                let res = filter_option_items(&self.option_items, &self.search, self.show_all, true);
                if let Some(&orig_idx) = res.indices.get(self.cursor) {
                    self.flag_sel.toggle(orig_idx);
                    self.move_cursor(1, false);
                }
            }
            _ => {
                if !self.current_cmd().is_empty() {
                    self.focus_finish = match self.focus_finish {
                        None => Some(FinishBtn::Run),
                        Some(FinishBtn::Run) => Some(FinishBtn::Edit),
                        Some(FinishBtn::Edit) => None,
                    };
                }
            }
        }
    }

    fn switch_tab(&mut self, delta: isize) {
        let pipe = matches!(self.view, View::PickCmd { mode: CmdMode::Pipe });
        let tabs = tabs_for_mode(pipe);
        let len = tabs.len() as isize;
        if len == 0 {
            return;
        }
        let next = ((self.tab_idx as isize + delta).rem_euclid(len)) as usize;
        self.tab_idx = next;
        self.show_all = false;
        self.cursor = 0;
        self.scroll = 0;
    }

    fn handle_esc(&mut self) {
        if matches!(self.view, View::AskAi) && matches!(self.ai_status, AiStatus::Loading { .. }) {
            self.ai_rx = None;
            self.ai_status = AiStatus::Idle;
            return;
        }
        if self.is_searchable_view() && !self.search.is_empty() {
            self.search.clear();
            self.cursor = 0;
            self.scroll = 0;
            return;
        }
        match self.view.clone() {
            View::PickCmd { mode: CmdMode::Root } | View::Hub => {
                self.outcome = Some(TuiOutcome::Cancelled);
            }
            View::AskAi => {
                self.ai_rx = None;
                self.ai_status = AiStatus::Idle;
                if self.stack.is_empty() {
                    self.open_cmd_view(CmdMode::Root);
                } else {
                    self.enter_hub();
                }
            }
            View::Walkthrough {
                wt_idx,
                step_idx,
                mut answers,
            } => {
                if step_idx == 0 {
                    self.open_cmd_view(CmdMode::Root);
                    return;
                }
                let wt = &WALKTHROUGHS[wt_idx];
                let mut prev = step_idx - 1;
                while prev > 0 {
                    answers.pop();
                    if let Some(skip) = wt.steps[prev].skip_if {
                        if skip(&answers) {
                            prev -= 1;
                            continue;
                        }
                    }
                    break;
                }
                answers.truncate(prev);
                self.enter_walkthrough_step(wt_idx, prev, answers);
            }
            View::PickCmd { mode: CmdMode::SudoWrap } => {
                if self.stack.len() > 1 {
                    self.undo();
                } else {
                    self.enter_hub();
                }
            }
            _ => {
                if self.stack.is_empty() {
                    self.outcome = Some(TuiOutcome::Cancelled);
                } else {
                    self.enter_hub();
                }
            }
        }
    }

    fn handle_click(&mut self, col: u16, row: u16) {
        let hit = self
            .last_hitboxes
            .iter()
            .find(|hb| hb.row == row && col >= hb.col_start && col <= hb.col_end)
            .map(|hb| hb.action.clone());
        let Some(action) = hit else {
            self.confirm_dangerous_run = None;
            return;
        };
        if !matches!(action, HitAction::RunNow) {
            self.confirm_dangerous_run = None;
        }
        match action {
            HitAction::Undo => self.undo(),
            HitAction::Clear => self.clear_all(),
            HitAction::Tab(idx) => {
                let pipe = matches!(self.view, View::PickCmd { mode: CmdMode::Pipe });
                let tabs = tabs_for_mode(pipe);
                if tabs.get(idx).copied() == Some("✦ Ask AI") {
                    self.open_ask_ai(None);
                    return;
                }
                self.tab_idx = idx;
                self.search.clear();
                self.show_all = false;
                self.cursor = 0;
                self.scroll = 0;
            }
            HitAction::ShowAll => {
                self.show_all = true;
                self.focus_finish = None;
            }
            HitAction::Back | HitAction::SkipToHub => {
                if self.stack.is_empty() {
                    self.open_cmd_view(CmdMode::Root);
                } else {
                    self.enter_hub();
                }
            }
            HitAction::ApplyFlags => self.apply_selected_flags(),
            HitAction::UseTypedArg => {
                if matches!(self.view, View::Walkthrough { .. }) {
                    self.cursor = 0;
                    self.activate_focused();
                } else {
                    self.confirm_arg_typed();
                }
            }
            HitAction::OpenAskAi => self.open_ask_ai(None),
            HitAction::AiSubmit => self.submit_ai_prompt(),
            HitAction::AiCustomize => {
                if !self.current_cmd().is_empty() {
                    self.enter_hub();
                }
            }
            HitAction::RunNow => self.try_run_current(),
            HitAction::PutOnPrompt => {
                let cur = self.current_cmd().trim().to_string();
                if !cur.is_empty() {
                    self.outcome = Some(TuiOutcome::Edit(cur));
                }
            }
            HitAction::Row(idx) => {
                self.focus_finish = None;
                self.cursor = idx;
                if matches!(self.view, View::PickFlags) {
                    let res =
                        filter_option_items(&self.option_items, &self.search, self.show_all, true);
                    if let Some(&orig_idx) = res.indices.get(idx) {
                        self.flag_sel.toggle(orig_idx);
                    }
                } else {
                    self.activate_focused();
                }
            }
        }
    }

    fn activate_focused(&mut self) {
        if let Some(btn) = self.focus_finish {
            match btn {
                FinishBtn::Run => self.try_run_current(),
                FinishBtn::Edit => {
                    self.confirm_dangerous_run = None;
                    let cur = self.current_cmd().trim().to_string();
                    if !cur.is_empty() {
                        self.outcome = Some(TuiOutcome::Edit(cur));
                    }
                }
            }
            return;
        }
        self.confirm_dangerous_run = None;

        if self.last_has_more && self.cursor == self.last_row_count {
            self.show_all = true;
            return;
        }

        match self.view.clone() {
            View::PickCmd { mode } => {
                let pipe_mode = matches!(mode, CmdMode::Pipe);
                let tabs = tabs_for_mode(pipe_mode);
                let entries = self.active_menu().to_vec();
                let res = filter_pick_rows(
                    &entries,
                    tabs,
                    self.tab_idx,
                    &self.search,
                    self.show_all,
                    &mode,
                );
                let Some(pick_row) = res.rows.get(self.cursor).cloned() else {
                    if !pipe_mode && !self.search.trim().is_empty() {
                        self.open_ask_ai(Some(self.search.clone()));
                    }
                    return;
                };
                match pick_row {
                    PickRow::Walkthrough(wi) => self.start_walkthrough(wi),
                    PickRow::AskAi(q) => self.open_ask_ai(Some(q)),
                    PickRow::AiExample(ex) => self.open_ask_ai(Some(ex.to_string())),
                    PickRow::Command(ci) => {
                        let picked = entries[ci].insert.clone();
                        let next_cmd = match mode {
                            CmdMode::Root => picked,
                            CmdMode::SudoWrap => format!("{} {picked}", self.current_cmd()),
                            CmdMode::Pipe => format!("{} | {picked}", self.current_cmd()),
                            CmdMode::And => format!("{} && {picked}", self.current_cmd()),
                            CmdMode::Or => format!("{} || {picked}", self.current_cmd()),
                        };
                        self.push_command(next_cmd, true);
                    }
                }
            }
            View::Walkthrough {
                wt_idx,
                step_idx,
                mut answers,
            } => {
                let wt = &WALKTHROUGHS[wt_idx];
                let step = &wt.steps[step_idx];
                let typed = sanitize_command_line(&self.search).trim().to_string();
                let answer = match step.kind {
                    StepKind::FreeText { default, .. } => {
                        if typed.is_empty() {
                            default.to_string()
                        } else {
                            typed
                        }
                    }
                    StepKind::Choices(opts) => {
                        let row_offset = usize::from(!typed.is_empty());
                        if !typed.is_empty() && self.cursor == 0 {
                            typed
                        } else {
                            let filtered: Vec<usize> = opts
                                .iter()
                                .enumerate()
                                .filter(|(_, (val, lbl))| {
                                    typed.is_empty()
                                        || val
                                            .to_ascii_lowercase()
                                            .contains(&typed.to_ascii_lowercase())
                                        || lbl
                                            .to_ascii_lowercase()
                                            .contains(&typed.to_ascii_lowercase())
                                })
                                .map(|(i, _)| i)
                                .collect();
                            let Some(idx) = self.cursor.checked_sub(row_offset) else {
                                return;
                            };
                            let Some(&oi) = filtered.get(idx) else {
                                return;
                            };
                            opts[oi].0.to_string()
                        }
                    }
                    StepKind::LocalFiles { .. } => {
                        let row_offset = usize::from(!typed.is_empty());
                        if !typed.is_empty() && self.cursor == 0 {
                            typed
                        } else {
                            let res =
                                filter_file_entries(&self.file_entries, &self.search, self.show_all);
                            let Some(idx) = self.cursor.checked_sub(row_offset) else {
                                return;
                            };
                            let Some(&fidx) = res.indices.get(idx) else {
                                return;
                            };
                            let fe = &self.file_entries[fidx];
                            if fe.is_dir {
                                format!("{}/", fe.name)
                            } else {
                                fe.name.clone()
                            }
                        }
                    }
                    StepKind::DaemonTargets { .. } => {
                        let row_offset = usize::from(!typed.is_empty());
                        if !typed.is_empty() && self.cursor == 0 {
                            typed
                        } else {
                            let res = filter_option_items(
                                &self.option_items,
                                &self.search,
                                self.show_all,
                                true,
                            );
                            let Some(idx) = self.cursor.checked_sub(row_offset) else {
                                return;
                            };
                            let Some(&iidx) = res.indices.get(idx) else {
                                return;
                            };
                            self.option_items[iidx].insert.clone()
                        }
                    }
                };
                answers.push(answer);
                self.enter_walkthrough_step(wt_idx, step_idx + 1, answers);
            }
            View::AskAi => match self.ai_status {
                AiStatus::Loading { .. } => {}
                AiStatus::Unconfigured => {
                    self.ai_provider = None;
                    let q = self.search.trim().to_string();
                    self.open_ask_ai(if q.is_empty() { None } else { Some(q) });
                }
                AiStatus::Idle | AiStatus::Error(_) => {
                    if !self.search.trim().is_empty() {
                        self.submit_ai_prompt();
                    } else if let Some(&ex) = AI_EXAMPLES.get(self.cursor) {
                        self.search = ex.to_string();
                        self.submit_ai_prompt();
                    }
                }
                AiStatus::Ready(_) => {
                    if !self.search.trim().is_empty() {
                        self.submit_ai_prompt();
                    }
                }
            },
            View::PickSubcmd => {
                let res = filter_option_items(&self.option_items, &self.search, self.show_all, true);
                let Some(&idx) = res.indices.get(self.cursor) else {
                    return;
                };
                let sub = self.option_items[idx].insert.clone();
                let next = format!("{} {sub}", self.current_cmd());
                self.push_command(next, true);
            }
            View::Hub => {
                let cards = build_hub_cards(&self.daemon);
                let Some(card) = cards.get(self.cursor) else {
                    return;
                };
                match card.kind {
                    HubCardKind::Target => self.open_items_view("target", View::PickTarget),
                    HubCardKind::Flags => self.open_items_view("flag", View::PickFlags),
                    HubCardKind::Arg => self.open_arg_view(None),
                    HubCardKind::Pipe => self.open_cmd_view(CmdMode::Pipe),
                    HubCardKind::ChainSave => {
                        self.reset_list_nav();
                        self.view = View::PickChain;
                    }
                }
            }
            View::PickFlags => self.apply_selected_flags(),
            View::PickValue => {
                let Some(it) = self.option_items.get(self.cursor) else {
                    return;
                };
                let val = shell_quote_arg(&it.insert);
                let next = format!("{} {val}", self.current_cmd());
                self.push_command(next, true);
            }
            View::PickTarget => {
                let res = filter_option_items(&self.option_items, &self.search, self.show_all, true);
                let Some(&idx) = res.indices.get(self.cursor) else {
                    return;
                };
                let target = shell_quote_arg(&self.option_items[idx].insert);
                let next = format!("{} {target}", self.current_cmd());
                self.push_command(next, true);
            }
            View::PickArg { .. } => {
                let typed = self.search.trim().to_string();
                let res = filter_file_entries(&self.file_entries, &self.search, self.show_all);
                if !typed.is_empty() {
                    if self.cursor == 0 {
                        self.confirm_arg_typed();
                        return;
                    }
                    if let Some(&fidx) = res.indices.get(self.cursor - 1) {
                        let fe = &self.file_entries[fidx];
                        let raw = if fe.is_dir {
                            format!("{}/", fe.name)
                        } else {
                            fe.name.clone()
                        };
                        self.append_arg(&raw);
                    }
                } else if let Some(&fidx) = res.indices.get(self.cursor) {
                    let fe = &self.file_entries[fidx];
                    let raw = if fe.is_dir {
                        format!("{}/", fe.name)
                    } else {
                        fe.name.clone()
                    };
                    self.append_arg(&raw);
                }
            }
            View::PickChain => match self.cursor {
                0 => self.open_cmd_view(CmdMode::And),
                1 => self.open_cmd_view(CmdMode::Or),
                2 => self.open_arg_view(Some(">".to_string())),
                3 => self.open_arg_view(Some(">>".to_string())),
                _ => {}
            },
        }
    }

    fn confirm_arg_typed(&mut self) {
        let typed = self.search.trim().to_string();
        if !typed.is_empty() {
            self.append_arg(&typed);
        }
    }

    fn append_arg(&mut self, raw: &str) {
        let quoted = shell_quote_arg(raw);
        let redir_op = match &self.view {
            View::PickArg { redir_op } => redir_op.clone(),
            _ => None,
        };
        let next = if let Some(op) = redir_op {
            format!("{} {op} {quoted}", self.current_cmd())
        } else {
            format!("{} {quoted}", self.current_cmd())
        };
        self.push_command(next, true);
    }

    fn apply_selected_flags(&mut self) {
        let res = filter_option_items(&self.option_items, &self.search, self.show_all, true);
        let fallback_orig = res.indices.get(self.cursor).copied();
        let chosen = self.flag_sel.ordered_inserts(&self.option_items, fallback_orig);
        if chosen.is_empty() {
            return;
        }
        let single_flag = chosen.len() == 1;
        let next = format!("{} {}", self.current_cmd(), chosen.join(" "));
        self.push_command(next, single_flag);
    }
}

#[allow(dead_code)]
pub fn run_tui(cwd: &str, initial_buf: &str) -> TuiOutcome {
    run_tui_with_opts(cwd, initial_buf, "zsh", RenderOptions::from_env())
}

pub fn run_tui_with_opts(
    cwd: &str,
    initial_buf: &str,
    shell_name: &str,
    render_opts: RenderOptions,
) -> TuiOutcome {
    let cwd_owned = cwd.to_string();
    let init_owned = initial_buf.to_string();
    let shell_owned = shell_name.to_string();

    let res = panic::catch_unwind(move || {
        let mut tty = match Tty::open() {
            Ok(t) => t,
            Err(_) => return TuiOutcome::Cancelled,
        };
        let mut app = App::new_with_opts(
            &cwd_owned,
            &init_owned,
            LiveBackend::new(),
            &shell_owned,
            render_opts,
        );

        loop {
            let (cols, rows) = tty.size();
            let frame = app.render(cols, rows);
            if tty.write_frame(&frame).is_err() {
                return TuiOutcome::Cancelled;
            }
            let wait_ms = if matches!(app.ai_status, AiStatus::Loading { .. }) {
                80
            } else {
                250
            };
            if let Some(ev) = tty.poll_event(wait_ms) {
                app.handle_event(ev);
            }
            app.poll_ai();
            if let Some(outcome) = app.outcome.take() {
                return outcome;
            }
        }
    });

    res.unwrap_or(TuiOutcome::Cancelled)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct EngineBackend {
        engine: SuggestEngine,
    }

    impl TuiBackend for EngineBackend {
        fn raw_menu(&mut self, pipe_only: bool) -> String {
            self.engine.raw_menu_tsv(pipe_only)
        }
        fn raw_items(&mut self, cwd: &str, buf: &str, want_kind: &str) -> String {
            self.engine.raw_items_tsv(cwd, buf, want_kind)
        }
        fn raw_state(&mut self, cwd: &str, buf: &str) -> String {
            self.engine.raw_state_tsv(cwd, buf)
        }
    }

    fn new_test_app(init: &str) -> App<EngineBackend> {
        let backend = EngineBackend {
            engine: SuggestEngine::new(),
        };
        let mut app = App::new("/tmp", init, backend);
        let _ = app.render(110, 34);
        app
    }

    #[test]
    fn test_git_direct_subcmd_top6_and_run() {
        let mut app = new_test_app("");
        for ch in "git".chars() {
            app.handle_event(InputEvent::Char(ch));
        }
        let _ = app.render(110, 34);
        app.handle_event(InputEvent::Enter);
        assert_eq!(app.view, View::PickSubcmd);
        let _ = app.render(110, 34);
        assert_eq!(app.last_row_count, 6);
        assert!(app.last_has_more);

        app.handle_event(InputEvent::Enter);
        assert_eq!(app.current_cmd(), "git status");
        assert_eq!(app.view, View::Hub);
        app.handle_event(InputEvent::CtrlR);
        assert_eq!(app.outcome, Some(TuiOutcome::Run("git status".into())));
    }

    #[test]
    fn test_curl_auto_chain_value_pipe_jq_and_edit() {
        let mut app = new_test_app("");
        for ch in "curl".chars() {
            app.handle_event(InputEvent::Char(ch));
        }
        let _ = app.render(110, 34);
        app.handle_event(InputEvent::Enter);
        assert_eq!(app.view, View::Hub);

        let _ = app.render(110, 34);
        assert_eq!(app.daemon.target_count, 0);
        app.handle_event(InputEvent::Enter);
        assert_eq!(app.view, View::PickFlags);

        for ch in "request method".chars() {
            app.handle_event(InputEvent::Char(ch));
        }
        let _ = app.render(110, 34);
        app.handle_event(InputEvent::Enter);
        assert_eq!(app.view, View::PickValue);

        let post_idx = app
            .option_items
            .iter()
            .position(|it| it.insert == "POST")
            .expect("POST preset present");
        app.cursor = post_idx;
        let _ = app.render(110, 34);
        app.handle_event(InputEvent::Enter);
        assert_eq!(app.current_cmd(), "curl --request POST");
        assert_eq!(app.view, View::Hub);

        let pipe_idx = build_hub_cards(&app.daemon)
            .iter()
            .position(|c| c.kind == HubCardKind::Pipe)
            .expect("Pipe card present");
        app.cursor = pipe_idx;
        let _ = app.render(110, 34);
        app.handle_event(InputEvent::Enter);
        assert_eq!(app.view, View::PickCmd { mode: CmdMode::Pipe });

        let pipe_cmd = if app
            .backend
            .engine
            .index
            .read()
            .unwrap()
            .commands
            .contains_key("jq")
        {
            "jq"
        } else {
            "sort"
        };
        for ch in pipe_cmd.chars() {
            app.handle_event(InputEvent::Char(ch));
        }
        let _ = app.render(110, 34);
        app.handle_event(InputEvent::Enter);
        assert_eq!(app.current_cmd(), format!("curl --request POST | {pipe_cmd}"));

        app.handle_event(InputEvent::CtrlE);
        assert_eq!(
            app.outcome,
            Some(TuiOutcome::Edit(format!("curl --request POST | {pipe_cmd}")))
        );
    }

    #[test]
    fn test_sudo_rm_safety_and_undo_clear() {
        let mut app = new_test_app("");
        for ch in "rm".chars() {
            app.handle_event(InputEvent::Char(ch));
        }
        let _ = app.render(110, 34);
        app.handle_event(InputEvent::Enter);
        assert!(app.daemon.safety.contains("permanently"));

        app.clear_all();
        assert_eq!(app.view, View::PickCmd { mode: CmdMode::Root });
        for ch in "sudo".chars() {
            app.handle_event(InputEvent::Char(ch));
        }
        let _ = app.render(110, 34);
        app.handle_event(InputEvent::Enter);
        assert_eq!(app.current_cmd(), "sudo");
        assert_eq!(
            app.view,
            View::PickCmd {
                mode: CmdMode::SudoWrap
            }
        );

        let wrap_target = if app
            .backend
            .engine
            .index
            .read()
            .unwrap()
            .commands
            .contains_key("systemctl")
        {
            "systemctl"
        } else {
            "git"
        };
        for ch in wrap_target.chars() {
            app.handle_event(InputEvent::Char(ch));
        }
        let _ = app.render(110, 34);
        app.handle_event(InputEvent::Enter);
        assert_eq!(app.current_cmd(), format!("sudo {wrap_target}"));
        assert_eq!(app.view, View::PickSubcmd);

        app.handle_event(InputEvent::CtrlZ);
        assert_eq!(app.current_cmd(), "sudo");
    }

    #[test]
    fn test_ls_show_all_and_multi_flag_toggle() {
        let mut app = new_test_app("ls ");
        assert_eq!(app.view, View::Hub);
        let _ = app.render(110, 34);
        app.handle_event(InputEvent::Enter);
        assert_eq!(app.view, View::PickFlags);
        let _ = app.render(110, 34);
        assert_eq!(app.last_row_count, 6);
        assert!(app.last_has_more);

        app.handle_event(InputEvent::Tab);
        app.handle_event(InputEvent::Down);
        app.handle_event(InputEvent::Tab);
        app.handle_event(InputEvent::Enter);
        assert_eq!(app.current_cmd(), "ls -l --human-readable");
    }

    #[test]
    fn test_pick_arg_typed_priority_and_back() {
        let dir = format!("/tmp/zsh-suggestd-arg-test-{}", std::process::id());
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/output.log"), b"hi").unwrap();

        let backend = EngineBackend {
            engine: SuggestEngine::new(),
        };
        let mut app = App::new(&dir, "cat ", backend);
        assert_eq!(app.view, View::Hub);
        let cards = build_hub_cards(&app.daemon);
        app.cursor = cards.iter().position(|c| c.kind == HubCardKind::Arg).unwrap();
        let _ = app.render(110, 34);
        app.handle_event(InputEvent::Enter);
        assert_eq!(app.view, View::PickArg { redir_op: None });

        for ch in "out".chars() {
            app.handle_event(InputEvent::Char(ch));
        }
        let _ = app.render(110, 34);
        app.handle_event(InputEvent::Enter);
        assert_eq!(app.current_cmd(), "cat out");

        app.handle_event(InputEvent::CtrlZ);
        let cards2 = build_hub_cards(&app.daemon);
        app.cursor = cards2.iter().position(|c| c.kind == HubCardKind::Arg).unwrap();
        let _ = app.render(110, 34);
        app.handle_event(InputEvent::Enter);
        for ch in "out".chars() {
            app.handle_event(InputEvent::Char(ch));
        }
        let _ = app.render(110, 34);
        app.handle_event(InputEvent::Down);
        app.handle_event(InputEvent::Enter);
        assert_eq!(app.current_cmd(), "cat output.log");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_fuzzy_typo_walkthrough_and_ask_ai_fallback() {
        let mut app = new_test_app("");
        let menu = app.active_menu();
        assert_eq!(
            menu.iter().find(|e| e.insert == "ls").map(|e| e.desc.as_str()),
            Some("List files")
        );
        assert_eq!(
            menu.iter().find(|e| e.insert == "rm").map(|e| e.desc.as_str()),
            Some("Delete files")
        );

        for ch in "fnd big fil".chars() {
            app.handle_event(InputEvent::Char(ch));
        }
        let frame = app.render(110, 34);
        assert!(frame.contains("Find big / large files"));
        assert!(frame.contains("Ask AI: \"fnd big fil\""));

        app.handle_event(InputEvent::Enter);
        assert!(matches!(app.view, View::Walkthrough { step_idx: 0, .. }));
        let _ = app.render(110, 34);
        app.handle_event(InputEvent::Enter); // '.' -> step 1
        assert!(matches!(app.view, View::Walkthrough { step_idx: 1, .. }));
        let _ = app.render(110, 34);
        app.handle_event(InputEvent::Down); // +100M
        app.handle_event(InputEvent::Enter);
        assert_eq!(app.view, View::Hub);
        assert_eq!(app.current_cmd(), "find . -type f -size +100M");
    }

    #[test]
    fn test_dangerous_ai_and_caution_require_two_step_run_confirmation() {
        // AI-generated command with a safety warning requires 2-step Ctrl+R confirmation
        let mut app = new_test_app("");
        let (tx, rx) = mpsc::channel();
        app.view = View::AskAi;
        app.ai_rx = Some(rx);
        tx.send(Ok(AiResult {
            cmd: "sudo systemctl restart nginx".into(),
            summary: "Restart nginx".into(),
            steps: vec![],
            model: "Ollama · test".into(),
        }))
        .unwrap();
        app.poll_ai();
        assert!(app.is_ai_origin());
        assert!(!app.daemon.safety.is_empty());

        app.handle_event(InputEvent::CtrlR);
        assert!(app.outcome.is_none());
        assert!(app.is_confirming_run());
        let confirm_frame = app.render(110, 34);
        assert!(confirm_frame.contains("Confirm Run!"));

        app.handle_event(InputEvent::CtrlR);
        assert_eq!(
            app.outcome,
            Some(TuiOutcome::Run("sudo systemctl restart nginx".into()))
        );

        // Ctrl+E puts the command on the prompt immediately without extra confirmation
        app.outcome = None;
        app.handle_event(InputEvent::CtrlR);
        assert!(app.outcome.is_none());
        app.handle_event(InputEvent::CtrlE);
        assert_eq!(
            app.outcome,
            Some(TuiOutcome::Edit("sudo systemctl restart nginx".into()))
        );

        // Unflagged AI command runs on first Ctrl+R
        let mut safe_app = new_test_app("");
        let (tx2, rx2) = mpsc::channel();
        safe_app.view = View::AskAi;
        safe_app.ai_rx = Some(rx2);
        tx2.send(Ok(AiResult {
            cmd: "ls -la".into(),
            summary: "List files".into(),
            steps: vec![],
            model: "Ollama · test".into(),
        }))
        .unwrap();
        safe_app.poll_ai();
        safe_app.handle_event(InputEvent::CtrlR);
        assert_eq!(safe_app.outcome, Some(TuiOutcome::Run("ls -la".into())));

        // Non-AI CAUTION command requires 2-step confirmation
        let mut rm_app = new_test_app("rm -rf /tmp/foo");
        assert!(rm_app.daemon.safety.starts_with("CAUTION:"));
        rm_app.handle_event(InputEvent::CtrlR);
        assert!(rm_app.outcome.is_none());
        assert!(rm_app.is_confirming_run());
        rm_app.handle_event(InputEvent::CtrlR);
        assert_eq!(
            rm_app.outcome,
            Some(TuiOutcome::Run("rm -rf /tmp/foo".into()))
        );
    }

    #[test]
    fn test_pick_target_quotes_unsafe_tokens() {
        let mut app = new_test_app("npm run ");
        app.view = View::PickTarget;
        app.option_items = vec![OptionItem {
            insert: "build; touch /tmp/x".into(),
            label: "bad".into(),
            desc: "bad".into(),
            takes_value: false,
            values: vec![],
        }];
        let _ = app.render(110, 34);
        app.handle_event(InputEvent::Enter);
        assert_eq!(app.current_cmd(), "npm run 'build; touch /tmp/x'");
    }
}
